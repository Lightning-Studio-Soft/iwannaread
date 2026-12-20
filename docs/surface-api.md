# Surface API (frozen)

The contract between the app and each platform's overlay backend, frozen in Phase 2 ([ADR 0002](decisions/0002-surface-api-frozen-in-iwr-surface.md)). The code is `crates/surface` (`iwr-surface`); its doc comments state each rule, and its unit tests check them. Wayland layer-shell semantics are the reference. Every backend runs inside iced_layershell's daemon ([ADR 0001](decisions/0001-x11-backend-inside-iced-layershell.md)), so the app is one iced program on every platform.

| Backend | State | Implemented in |
|---|---|---|
| Wayland layer-shell | Built | `iwr_surface::LayerShell`; iced_layershell |
| X11, and GNOME through XWayland | Built (Phase 2) | `iwr_surface::X11`; `third_party/iced_layershell/src/x11/` |
| Win32 | Built (Phase 3) | `iwr_surface::Win32`; `third_party/iced_layershell/src/win32/` (patch 0006) |
| AppKit | Built (Phase 4; checked on Linux, the Mac e2e is pending: [appkit-backend](phase4/appkit-backend.md)) | `iwr_surface::AppKit`; `third_party/iced_layershell/src/appkit/` (patch 0007) |

## Coordinates

- Every rectangle the app and a backend exchange is in **global logical coordinates**: top-left origin of the desktop layout, y down, logical pixels (points on macOS). `Output::rect` and the panel are in them.
- A full-output surface has a **surface-local** frame: same units, origin at its output's top-left (`Output::to_local`, `to_global`). Input regions and drawing are surface-local.
- Backends convert at their edge, never the app. X11: root pixels divided by the scale; a monitor's origin is its pixel origin divided by the smallest scale, its size its pixels divided by its own scale. Win32: physical pixels with each monitor's own scale (`output::physical_to_logical`). AppKit: flipped against `NSScreen.screens[0]`, never `NSScreen.main`, which follows our own key window (`output::flip_bottom_left`).

## Outputs

```rust
pub struct Output {
    pub id: String,        // stable: Wayland output name, RandR monitor, Win32 device name, AppKit display UUID; "" = not reported yet
    pub name: String,      // for people; not unique
    pub rect: Rect,        // the whole output
    pub work_area: Rect,   // minus panels, docks, the taskbar, exclusive zones
    pub safe_area: Rect,   // minus the notch (AppKit); elsewhere = rect
    pub scale: Option<f32>,
}
```

- The output list and its changes come from the host (`layershell::outputs`, from iced_layershell's output-layout event). That event carries only a name and a rectangle, so on both built backends `work_area` and `safe_area` equal `rect` and `scale` is `None`. On Mutter the X11 backend reports each monitor already cut to its work area.
- Persisted placements store the id and the geometry: Win32 device names (`\\.\DISPLAYn`) are not known to survive hotplug.
- The panel's default place is inside `usable(true)`: the safe area (the overlay may cover panels, never the notch).

`OutputSelector`:

| Selector | Resolves to |
|---|---|
| `Active` (default) | The active app's screen on every backend: the compositor's focused output on layer-shell, the foreground window's monitor on Win32, and on AppKit the screen of the frontmost other app's frontmost window (`CGWindowListCopyWindowInfo`: owner pid, layer 0, bounds, no Screen Recording grant needed), else the first screen |
| `Named(id)` | The output with that `id`; a missing id is the backend's to handle (layer-shell falls back to its own choice) |
| `Containing(rect)` | The output holding the centre of `rect`, else the nearest: the game window from the capture geometry, or the panel. Resolved to `Named` before the request |

**Changing output** is make before break on every backend: open a surface on the new output, remove the old one once the new one is open (the overlay's hand-off). A backend may move one native window inside that, but the app never asks it to.

## Surfaces

`OverlaySurfaceSpec`, checked by `OverlaySurfaceSpec::validate` and then by the backend:

| Field | Meaning | Overlay | Picker | Settings sheet |
|---|---|---|---|---|
| `namespace` | Layer namespace, X11 `WM_CLASS`, window title | `iwannaread-overlay` | `iwannaread-picker` | `iwannaread-settings` |
| `kind` | `Overlay`: transparent, never focused unless its keyboard says so. `Sheet`: opaque, keyboard on demand | Overlay | Overlay | Sheet |
| `anchor` | Edges attached to, relative to the whole output; all four fill it | all | all | top, bottom, the side away from the panel |
| `margins` | Offsets from the anchored edges | 0 | 0 | 0 |
| `size` | `None`, or a zero dimension, takes that axis from the anchors (which must hold both edges) | `None` | `None` | width 420 (at most the output's), height 0 |
| `layer` | background, bottom, top, overlay | overlay | overlay | overlay |
| `keyboard` | `None`; `OnDemand` (focus only when clicked, handed back on close); `Exclusive` | none | none; exclusive over a capture card's mirror | on demand (required for a sheet) |
| `input_region` | `Empty`, `Full`, or at most 8 axis-aligned `Rects`, surface-local; from the first frame | empty; then the grip and close mark (Reading) or full (Arrange) | full | full |
| `output` | `OutputSelector` | the panel's output | each output | the panel's output |
| `avoid_reserved_areas` | Keep out of panels and exclusive zones | no | no | yes (a bar with the tray stays usable) |
| `exclude_from_capture` | Hide from screen capture where the platform can | yes | yes | yes |

The translator uses **one full-output surface and draws the panel inside it**. Moving the panel is client-side, so dragging never needs a round-trip to the compositor, and the input region follows the panel.

Settings are a **sheet**, never a normal window: a normal window opened behind a fullscreen game on sway and niri, and Hyprland tiled it and took the game out of fullscreen (Phase 1 overlay e2e). On Win32 nothing lets the overlay take keys while the game stays active (S6), so the backend realises a sheet as a separate topmost window that activates when clicked, and reports `sheet: TopmostWindow`. On AppKit the non-activating panel itself can become key when clicked.

## What a backend promises, refuses and reports

`SurfaceBackend` (`crates/surface/src/backend.rs`):

- `capabilities()`, constant per backend:

  | | Layer-shell | X11 | Win32 | AppKit |
  |---|---|---|---|---|
  | `available` | yes | yes | yes | yes |
  | `stacking` | `Guaranteed` | `BestEffort` (guaranteed on Mutter; elsewhere the override-redirect overlay re-raises itself) | `BestEffort` (a topmost game started later covers it) | `Guaranteed` |
  | `input_region` | `Exact` (`wl_region`) | `Exact` (XShape) | `Exact` (input windows) | `Exact` (proxy panels) |
  | `sheet` | `OnOverlayLayer` | `OnOverlayLayer` | `TopmostWindow` | `OnOverlayLayer` |
  | `reserved_areas` | `Reachable` | `MayBeAvoided` (Mutter keeps managed windows in the work area) | `Reachable` | `Reachable` |
  | `capture_exclusion` | `NotExcluded` | `NotExcluded` | `Excluded` (`Win32::capture_exclusion` reads the build: `BlackedOut` before Windows 10 2004, `NotExcluded` under Wine) | `NotExcluded`: `sharingType = .none` kept the panels out of `screencapture` and of a ScreenCaptureKit screenshot on macOS 26.6, but Apple documents it for CGWindowList captures only and ScreenCaptureKit video streams were not measured, so it is not promised. iwannaread's own capture leaves them out with its content filter |
  | `needs_compositing_manager` | no | yes | no | no |

- `check(spec)`: the contract first (`Invalid { field, reason }`), then `Unsupported { backend, field }` for what the platform cannot honour (`keyboard: OnDemand` on a Win32 or AppKit overlay surface; `keyboard: Exclusive` on AppKit), `MissingPermission` for a permission the user has not given (macOS), `NotAvailable` for an unbuilt backend. The app opens nothing for a refused spec and logs `surface_refused`; it never degrades silently.
- `capture_exclusion(spec)`: what `exclude_from_capture` achieved. The self-OCR guard treats a capture as containing the overlay unless the capture source keeps it out (window capture, a capture card) or this is `Excluded` (`overlay_in_capture`; the pipeline's `overlay_hidden_from_capture`). `BlackedOut` still hides the game text under the overlay.
- `iwannaread probe` prints the chosen backend's capabilities as `surface`; every backend is implemented (`Backend::implemented`).

## The host: iced_layershell

`iwr_surface::layershell` turns checked specs into iced_layershell's requests; the overlay uses nothing else of iced_layershell's surface settings.

| Surface API | iced_layershell |
|---|---|
| open (`new_surface`, after `check`) | `NewLayerShell { settings, id }` (`Message::layershell_open`) |
| `input_region` | `SetInputRegion(ActionCallback::from_rects)`: rectangles rounded outwards, kept for X11 |
| close | `RemoveWindow` |
| change output | `NewLayerShell` on the new output, then `RemoveWindow` of the old |
| outputs | `output_layout_subscription` |
| the size a surface got | `window::Event::Opened`, then `Resized` |
| `avoid_reserved_areas` | `exclusive_zone`: `None` to avoid, `Some(-1)` to ignore |
| `output` | `OutputOption::OutputName(id)`, or `None` for `Active` |
| the backend | `Settings::backend`: `LayerShell` or `X11(X11Settings)` |

Compositor blur behind the backplates (`SetBlurRegion`) is a layer-shell extra outside the surface API; elsewhere the overlay blurs the captured frame itself.

## Backend mapping

How each platform realises the spec. X11 details: [x11-overlay](phase2/x11-overlay.md), [x11-settings](phase2/x11-settings.md); Win32: [S6](spikes/S6-win32.md), [S6 on Windows](spikes/S6-win32-windows.md), [S7](spikes/S7-win32-iced.md); AppKit: [S6 AppKit](spikes/S6-appkit.md).


| Spec | Wayland layer-shell (exists) | X11, incl. GNOME via XWayland (Phase 2: `third_party/iced_layershell/src/x11/`, ADR 0001) | Win32 (Phase 3: `third_party/iced_layershell/src/win32/`, patch 0006) | AppKit (Phase 4: `third_party/iced_layershell/src/appkit/`, patch 0007) |
|---|---|---|---|---|
| Overlay layer | `zwlr_layer_shell_v1` layer `overlay` | ARGB window, `_NET_WM_STATE_ABOVE`, `_NET_WM_WINDOW_TYPE_UTILITY`. Openbox stacks a focused fullscreen window above ABOVE windows, so outside Mutter the overlay is override-redirect and re-raises itself when another window is mapped, restacked or activated (`X11Settings::override_redirect`, `IWR_X11_OVERRIDE_REDIRECT`; the managed control run on Openbox was covered by the game, docs/phase2/x11-overlay.md) | `WS_EX_TOPMOST`, best effort: re-raised on every foreground change **and** checked with a z-order query afterwards (the event alone lost the race, S6). A topmost game started later still covers it | `NSPanel` at level 1000 (`.screenSaver`) **plus** collection behaviour `canJoinAllSpaces \| canJoinAllApplications \| fullScreenAuxiliary \| stationary \| ignoresCycle`: the level orders windows only within a Space, so the panel must also join the full-screen app's Space (S6: the overlay with this set, shown before the app went full screen, appeared over it; a panel created on a full-screen Space showed with any flags. Keep the set) |
| Anchors, margins, size | layer-surface anchor, margin, size | Window geometry from the RandR monitor's root rectangle: layer-shell placement (`x11/geometry.rs::place`) in logical pixels, times the scale. **On Mutter (managed) the monitor is cut to its work area** (`_GTK_WORKAREAS_D0`, else `_NET_WORKAREA`; `geometry::usable`), and that is the output the app is told: Mutter keeps undecorated managed windows inside it and moved a monitor-sized overlay 32 px down under the top bar. `_NET_WM_WINDOW_TYPE_DOCK` escapes the cut but broke pointer delivery to the game on GNOME 50, so it is not used | Window rect from the monitor's full rect (`rcMonitor`), not the work area (S6) | Frame from `NSScreen.frame` |
| Keyboard none | `keyboard_interactivity = none` | `WM_HINTS` input=False, `SKIP_TASKBAR`, `SKIP_PAGER`, `WM_PROTOCOLS` without `WM_TAKE_FOCUS`, `_NET_WM_USER_TIME` 0 | All of `WS_EX_NOACTIVATE`, `WM_MOUSEACTIVATE → MA_NOACTIVATE`, `SW_SHOWNOACTIVATE` and `WS_EX_TOOLWINDOW`. With `DefWindowProc` answering `WM_MOUSEACTIVATE`, one click activated the overlay (S6, Wine) | `.nonactivatingPanel` from creation, `canBecomeKey = false`, `orderFrontRegardless` (S6: never key, its app never active, the game kept its key window) |
| Keyboard on-demand (the sheet) | `keyboard_interactivity = on_demand`: focus only when clicked | `WM_HINTS` input = True; mapping never focuses it (`_NET_WM_USER_TIME` 0); a click calls `SetInputFocus`, closing hands the focus back through `_NET_ACTIVE_WINDOW`. Override-redirect where the overlay is, managed on Mutter ([x11-settings](phase2/x11-settings.md)) | **No equivalent that keeps the game focused** (S6): the sheet is a separate topmost normal window | `canBecomeKey = true` on the same non-activating panel: a click makes it key and keys go to it; the click also activates our app (S6), so closing or hiding the sheet while ours is active gives the activation back to the app frontmost before it (an NSWorkspace activation observer; `yieldActivationToApplication:` plus `activateFromApplication:options:`, cooperative activation from macOS 14), the Win32 rule |
| Input region empty | empty `wl_region` (`events_transparent` from the first commit) | empty XShape input region | `WS_EX_TRANSPARENT \| WS_EX_LAYERED` | `ignoresMouseEvents = true` |
| Input region = rects | `wl_region` with the rects | XShape input = rects, from `ActionCallback::rects()` (the callback keeps its rectangles since patch 0004). **On GNOME, unmap, wait for Withdrawn, then re-map to apply a region that grows** (S1; `X11Settings::grow_by_remap`, default on Mutter) | **One owned input window per rect**, raised explicitly. Make it `WS_EX_NOREDIRECTIONBITMAP` with no content: DWM draws nothing for it, but it is hit-tested by its rectangle (S7). S6 used a layered window at alpha 1/255; the visual surface stays click-through. It met 7/7 hit-test cases; a 15 ms pointer poll and a low-level mouse hook met 6/7 (the first click after jumping onto the grip went to the game), alpha hit-testing and `HTTRANSPARENT` 5/7 (S6, Wine) | **One small non-activating proxy panel per rect** (alpha 0.01 or 0): it met every case and never became key. Toggling `ignoresMouseEvents` from a timer or a mouse monitor sent a click that arrives with the pointer to the wrong window (0/3 at 0 ms); `hitTest:` and transparent pixels, a `CAMetalLayer`'s included, never pass clicks to other apps (S6) |
| Output | `OutputOption::OutputName(id)`, or none for `Active`; a new output means a new surface | Each RandR monitor is an output with its own scale (`Xft.dpi`, when set, wins for all); on Mutter cut to its work area; a new output means a new window | `EnumDisplayMonitors`; "active" is the foreground window's monitor; another output means `SetWindowPos` on the same window (S6) | `NSScreen`, matched by display UUID |
| Exclude from capture | Not needed: capture the game's toplevel (S5/capture spike) | Window capture (XComposite pixmap): the overlay is not in the game's pixmap; `iwannaread run` on Openbox never read its own English drawn over the line (docs/phase2/x11-overlay.md). Root (output) capture paints our windows black and reports `excludes_overlays` false | `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)`. It needs DWM, blacks out before Windows 10 2004, and is a stub that fails in Wine 11 (S6) | `SCContentFilter(excludingApplications: [self])` in our own capture. `sharingType = .none` stays on every panel: on macOS 26.6 it kept the overlay out of `screencapture` and of another app's ScreenCaptureKit screenshot (docs/phase4/appkit-backend.md, with a control). Apple documents it for CGWindowList captures only and streams were not measured, so the backend still reports `NotExcluded` |
| Transparency | ARGB buffer; **wgpu only** (see below) | 32-bit TrueColor visual, iced_wgpu with premultiplied alpha. **Needs a compositing manager**: without one the X server shows the window opaque and the overlay paints the screen black; the backend warns when `_NET_WM_CM_S<n>` has no owner | DirectComposition swap chain: wgpu 28's `Dx12SwapchainKind::DxgiFromVisual` with `CompositeAlphaMode::PreMultiplied` on a `WS_EX_NOREDIRECTIONBITMAP` window, no fork patch. iced blends in linear light (sRGB view) and DWM composes in sRGB, as on Linux (S7). The S6 prototype's `UpdateLayeredWindow` gave exact per-pixel alpha only with a compositor | `CAMetalLayer` `opaque = false` |
| Scale | `wp_fractional_scale_v1` | Render at `Xft.dpi / 96`, position in root pixels (S1) | Per-Monitor V2 DPI, `WM_DPICHANGED`; every rect the backend sees is physical (S6, 144 DPI) | Integer backing scale factor. macOS has no fractional scale: a 2880×1864 panel is 1710×1107 points at 2x, rendered at 3420×2214 and downsampled (S6) |

## Rules learned in Phase 0

- **Transparency needs the wgpu renderer.** iced's tiny-skia fallback presents through softbuffer with an alpha-less `XRGB8888` buffer, so a "transparent" overlay paints the game black. The overlay must never fall back to tiny-skia. Evidence: the black niri/KWin frames in the first overlay run (`docs/spikes/overlay-layer-shell.md`).
- **Report the initial size.** iced_layershell reports it in `window::Event::Opened`, and only later changes in `Resized`. Ignoring `Opened` left the surface at 0×0 and clamped the panel to the origin.
- **The compositor re-picks the pointer surface only on motion.** After the input region changes, the panel gets `wl_pointer.enter` on the next motion event. Real users always move first; tests nudge the pointer.
- **Without layer-shell, startup must return an error.** On GNOME, Weston, and inside Flatpak on COSMIC, sway and niri, iced_layershell must return an error so the app can fall back. This is fixed by the vendored patch (`third_party/`, `patches/exwlshelleventloop/`) and verified on Weston (`docs/verification/phase0/no-panic/`).
- **Inside Flatpak, COSMIC, sway and niri hide layer-shell** via `wp_security_context_v1`; KWin keeps it (S4). The fallback there is a normal `xdg_toplevel`, which can't position itself.

## Phase 3: what the Win32 backend must implement

A `Backend::Win32` host inside iced_layershell, like X11, so the app does not change. From S6 (Wine and real Windows 11) and S7 (iced_wgpu on DirectComposition, 66/66):

Built: `third_party/iced_layershell/src/win32/` (patch 0006, `third_party/layershellev/README.iwannaread.md`), with every point below except the `WH_MOUSE_LL` fallback (`Emulated` is never needed while input windows work). `iwannaread overlay` runs on it on Windows, verified on a Windows 11 desktop with mixed-DPI monitors (81 of 81 checks); `run` is still Linux-only. Report and evidence: [phase3/win32-backend](phase3/win32-backend.md).

- **Rendering:** its own iced loop: `UserInterface::build`/`draw` and `Renderer::present` on a wgpu DX12 surface with `Dx12SwapchainKind::DxgiFromVisual` and `CompositeAlphaMode::PreMultiplied` on a `WS_EX_NOREDIRECTIONBITMAP` window. No winit, no fork patch. Fail creation if the surface does not offer premultiplied alpha.
- **Keyboard `None`:** all of `WS_EX_NOACTIVATE`, `WM_MOUSEACTIVATE → MA_NOACTIVATE`, `SW_SHOWNOACTIVATE`, `WS_EX_TOOLWINDOW` (`WS_EX_NOACTIVATE` alone still made the clicked window its thread's active window). Refuse `OnDemand` on an overlay surface; realise a `Sheet` as a topmost window that activates on click.
- **Click-through:** `WS_EX_LAYERED | WS_EX_TRANSPARENT` with `SetLayeredWindowAttributes(255, LWA_ALPHA)`.
- **Input rects:** one no-redirection input window per rectangle, no content, raised explicitly, carrying the visual surface's display affinity. A `WH_MOUSE_LL` toggle is the `Emulated` fallback (7/7 on real Windows; a pointer poll races).
- **Stacking:** `WS_EX_TOPMOST`, re-raised on foreground changes **and** checked with a z-order query afterwards.
- **Outputs:** `EnumDisplayMonitors`; `rect` from `rcMonitor`, `work_area` from `rcWork`; Per-Monitor V2 DPI; `WM_DPICHANGED` arrives re-entrantly from the backend's own `SetWindowPos`, so keep the new DPI, apply it after the call, re-lay out in logical units and ignore the suggested rectangle.
- **Capture:** `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)`, reported as `Excluded` only when the call succeeds (it fails in Wine 11, blacks out before Windows 10 2004).
- **Fonts:** load the CJK font explicitly (Windows' fallback drew kanji and kana in different faces).
- **Re-shows:** `hide`/`show` keep the composition content.
- `Backend::implemented` and `Capabilities::available` are set, and `check` is the real one: it refuses only `keyboard: OnDemand` on an overlay surface.

## Phase 4: what the AppKit backend must implement

From S6 on the Mac (41/41):

- `NSPanel`, `.nonactivatingPanel` from creation, level 1000 (`.screenSaver`) plus `canJoinAllSpaces | canJoinAllApplications | fullScreenAuxiliary | stationary | ignoresCycle`; `orderFrontRegardless`.
- Keyboard `None`: `canBecomeKey = false`. `OnDemand` (the sheet): `canBecomeKey = true` on the same panel. Refuse `Exclusive`.
- Click-through: `ignoresMouseEvents = true`; input rects as one non-activating proxy panel per rectangle (alpha 0.01 or 0). Never toggle `ignoresMouseEvents` from a timer or a monitor.
- Outputs: `NSScreen`, `id` the display UUID, `safe_area` from `safeAreaInsets` (the notch), coordinates flipped against `NSScreen.screens[0]`; integer backing scale.
- Capture: `sharingType = .none` and `SCContentFilter(excludingApplications: [self])`; report `MissingPermission` for Screen Recording or Accessibility.
- Tests wait for `occlusionState` (it turns `.visible` about 79 ms late) or read pixels, the level and `isVisible`. Capture on macOS 26 asks for consent twice (ScreenCaptureKit's picker, or plan for the re-consent): a capture-backend matter for Phase 4, not this API.

## Not decided yet

- What real Windows has not shown yet: exclusive fullscreen, independent flip under an overlay that redraws or where no MPO plane is free, HDR, elevated games (UIPI) and anti-cheat. DWM, mixed-DPI monitors and `WM_DPICHANGED` are settled (S6 and S7 on Windows). Display affinity is settled against GDI, Windows.Graphics.Capture and DXGI duplication: `WDA_EXCLUDEFROMCAPTURE` hides the overlay from all three. Independent flip held under a static overlay on a 1440p, 143 Hz monitor on the RTX: the game kept its MPO plane ([S7, "PresentMon and capture exclusion"](spikes/S7-win32-iced.md#presentmon-and-capture-exclusion)).
- X11: compositor blur and IME are not built; no window manager without EWMH was tried for the focus hand-back.
- The output-layout event carries no work area, safe area or scale; adding them is a change to the fork's layershellev (`OutputLayoutItem`), not to this API.

## History

Until Phase 2 this file was a draft with a list of thirteen changes from the S6 and S7 prototypes. ADR 0002 records each one as taken, adapted or left out, with the reason; the draft is in git history (`git log -- docs/surface-api.md`).
