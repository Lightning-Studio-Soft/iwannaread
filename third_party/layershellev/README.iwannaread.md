# Vendored layershellev

- **Upstream:** https://github.com/kora-desktop/exwlshelleventloop, crate `layershellev`.
- **Rev:** `2c4fa37c6d01e4f127a0bdbc102fae924c8eda32` (2026-10-07).
- **Patches:** `patches/exwlshelleventloop/0001-return-error-without-layer-shell.patch`, `0002-return-error-when-the-connection-is-lost.patch`, `0003-keep-the-pointer-when-capabilities-are-announced-again.patch`, `0004-x11-backend.patch` (iced_layershell only), `0005-bind-ext-background-effect-and-follow-its-capabilities.patch` (layershellev), `0006-win32-backend-and-wayland-gated-to-linux.patch` (both crates), `0007-appkit-backend.patch` (iced_layershell only).

## What the patch changes

Two crates are vendored (`third_party/layershellev`, `third_party/iced_layershell`):

- layershellev: `WindowState::build()` used to `.unwrap()` the `zwlr_layer_shell_v1` bind. The patch adds `LayerEventError::LayerShellNotSupported(BindError)` and returns it from both startup bind sites.
- iced_layershell: `multi_window::run()` called `.expect("Cannot create layershell")` on `build()`, so *any* startup failure panicked, even with layershellev fixed. The patch maps it to `Error::WindowCreationFailed`.

Apps then get an error they can handle on compositors without layer-shell (GNOME/Mutter, Weston), for example by falling back to the X11 backend under XWayland. Verified by `scripts/e2e/no-panic.sh` (evidence in `docs/verification/phase0/no-panic/`).

The two binds inside the running event loop are unchanged. They only run after a successful startup, by which point layer-shell is known to exist.

## The second patch: a lost connection is an error, not a panic

The event loop used to end with `.expect("Error during event loop!")`, so when the compositor went away the app panicked. On a real KDE desktop KWin crashed once and its wrapper restarted it within a second, on the same socket; Qt apps reconnected and iwannaread died (docs/phase2/capture-card.md "Real hardware").
- layershellev: the event loop's error is returned, as `LayerEventError::ConnectionLost` when the Wayland connection itself broke (reset, broken pipe, EOF, or a flush that fails), else `EventLoopRunError`.
- iced_layershell: `multi_window::run()` returns it as `Error::ConnectionLost` (or `Error::EventLoopFailed`) instead of dropping it.

The app then waits for the compositor's socket and starts itself again (`crates/app/src/main.rs`, `start_again_after_compositor_loss`). Verified by `scripts/e2e/compositor-restart.sh`: sway stopped and started again on the same socket, the same process back with its text, and a clean exit after 30 s when no compositor returns.

## The third patch: the pointer survives a second capabilities event

`wl_seat.capabilities` handling released the seat's pointer (and touch) whenever the capabilities were announced again *with* the pointer still in them, and created none. After every other announcement the app had no `wl_pointer` and got no clicks at all. The patch keeps the pointer while the capability is there and releases it only when the capability goes. Found while chasing clicks that stopped on a real desktop (docs/phase2/capture-card.md "Real hardware"). KWin in the Fedora VM announced the capabilities only once, even as USB input came and went (`scripts/vm/fedora/seat-test.sh`, with `WAYLAND_DEBUG`), so this is not shown to be the cause there.

## The fourth patch: an X11 backend (iced_layershell only)

The overlay runs on iced_layershell everywhere (ADR `docs/decisions/0001-x11-backend-inside-iced-layershell.md`). The patch adds an X11 backend to iced_layershell, so the same daemon runs on X11 sessions and on GNOME through XWayland:

- `Settings::backend` (`Backend::LayerShell`, the default, or `Backend::X11(X11Settings)`). `daemon(..).run()` hands an X11 program to `src/x11/mod.rs`; the Wayland path is untouched.
- `src/x11/mod.rs`: an x11rb event loop (calloop) that runs the program through iced_runtime's `UserInterface` and iced_wgpu on a depth-32 ARGB window per `NewLayerShell` (the S1 recipe: UTILITY type, ABOVE, STICKY, SKIP_TASKBAR, SKIP_PAGER, WM_HINTS input=False, no decorations). Placement from anchors, margins and size on the RandR monitor (`src/x11/geometry.rs`), at `Xft.dpi / 96`. `SetInputRegion` becomes the XShape input shape; on Mutter a grown region on a mapped window is applied by withdrawing and re-mapping it. Override-redirect overlay windows (default everywhere but Mutter) re-raise themselves when another window is mapped, restacked or activated. It warns when no compositing manager owns `_NET_WM_CM_S<n>`: without one the overlay cannot be transparent.
- `ActionCallback` keeps the rectangles as well as the `wl_region` closure (`ActionCallback::from_rects`), so a backend without `wl_region` can apply a region.
- `conversion::keymap` is `pub(crate)` for the X11 key events; `Cargo.toml` adds `x11rb`, `raw-window-handle` and `waycrate_xkbkeycode`.

- Since (docs/phase2/x11-settings.md): `KeyboardInteractivity::OnDemand` windows take the focus on click (`SetInputFocus`) and hand it back on close (`_NET_ACTIVE_WINDOW`); printable keysyms carry text, and `ModifiersChanged` is sent; clipboard actions through `window_clipboard` (`LayerShellClipboard::connect_handle`); `mouse::Interaction` sets the window cursor (`src/x11/cursor.rs`, x11rb `cursor` and `render`); a scale per RandR monitor (`src/x11/dpi.rs`, `Xft.dpi` wins when set; also compiled into iwr-capture); `ConfigureNotify` readback of where a window manager put a window; `X11Settings::work_area`.

Not implemented on X11 yet: blur, `SetExclusiveZone`, IME. Verified by `scripts/e2e/x11-overlay.sh` (docs/phase2/x11-overlay.md), `x11-settings.sh`, `x11-settings-gnome.sh`, `x11-monitors.sh` (docs/phase2/x11-settings.md). The crate's own unit tests (including `src/x11/geometry.rs`) do not build here: the vendored copy has no dev-dependencies (`iced`, `tempfile`).

## The fifth patch: ext-background-effect-v1 is bound, and its capabilities kept

KWin 6.7 offers only `ext_background_effect_manager_v1` for blur (never `org_kde_kwin_blur_manager`), and nothing was ever blurred behind our surfaces: every blur region logged "No blur protocol available" (docs/phase2/followups.md "Frosted in-place fills on KWin").
- Cause: the manager was bound lazily, in `set_blur_for_surface` and `set_blur_region_for_surface`, through `self.globals`. The event loop (`running_with_proxy_option`) takes `globals` out of the state before any surface asks for blur, so the bind never ran. KDE's manager worked only because it is also bound at startup. Not a version mismatch: KWin advertises version 1, which the client asks for.
- The patch binds it at startup next to KDE's, keeps the manager's `capabilities` flags (`WindowState::background_effect_blur()`: `None` before the first event), and logs them. A region is still sent without the blur capability: the compositor keeps it and blurs once the capability comes back.
- `set_blur_for_surface` no longer needs KDE's manager for the staging protocol (it took the staging path only inside the KDE branch, and used `wl_compositor`, which the event loop also takes; it now falls back to `cached_compositor`), and its disable path removes the staging object even without a KDE one.
- `background_effect::capability_bits` and `CAPABILITY_BLUR` decode the event.

KWin sends `capabilities(1)` only while its blur effect is loaded and `capabilities(0)` otherwise, at bind and again on every change, so the app counts blur from the capabilities, not the global (`crates/surface/src/wayland.rs`). Verified in the KDE Plasma VM (KWin 6.7.5): `set_blur_region` on the overlay's surface, and the game's text under a block smeared away (docs/phase2/blur.md).

## The sixth patch: a Win32 backend, and Wayland and X11 only on Linux

The overlay runs on iced_layershell on every platform (ADR 0001), so both crates must build for Windows and macOS, and Windows needs a backend.
- **Gating.** layershellev's Wayland dependencies are Linux-only in its `Cargo.toml`, and everything in its `lib.rs` sits in a `linux_only! { … }` block (a macro that puts `#[cfg(target_os = "linux")]` on each item, so the diff stays small). Off Linux, `src/portable.rs` supplies what an iced_layershell backend needs: `Anchor`, `Layer`, `KeyboardInteractivity`, `NewLayerShellSettings`, `OutputOption`, `StartMode`, `LayerTransition`, `OutputLayoutItem` and the other plain settings, copied from `events.rs` and `lib.rs`; `WlRegion`, `Connection` and `wl_keyboard::KeymapFormat` are uninhabited stand-ins, so the action types still name them. iced_layershell gates `multi_window`, `x11`, `conversion`, `session_hold`, `ime_preedit`, the Wayland-only events and `clipboard::connect` the same way; `Application` refuses to run off Linux.
- **`Backend::Win32`** (`settings.rs`) runs `src/win32/` from `Daemon::run`; any backend not built for the platform returns `Error::WindowCreationFailed` naming it. `Daemon::run` gains a `P::Renderer: 'static` bound (the backend builds the program's renderer through `Any`).
- **`src/win32/`** is the S6 and S7 recipe (docs/spikes/S6-win32-windows.md, S7-win32-iced.md; docs/surface-api.md "Phase 3"): wgpu on DX12 with a DirectComposition swap chain (`DxgiFromVisual`) and premultiplied alpha on `WS_EX_NOREDIRECTIONBITMAP` windows (`gpu.rs`, its own instance, since iced_wgpu's compositor cannot choose the presentation system); keyboard-less surfaces are `WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW` popups, click-through, shown with `SW_SHOWNOACTIVATE`; an input region is one owned input window per rectangle (no content); a surface that takes keys is a topmost window that activates on click (an `Exclusive` one also takes the foreground when it opens) and, if it is still the foreground window when it closes, hands the foreground back; topmost surfaces are raised again on a foreground change (`SetWinEventHook`) and checked with a z-order query that counts only windows a person could see (`cover.rs`: not cloaked, not fully transparent, not empty; tested in `crates/surface`) and backs off while one window keeps covering them; outputs come from `EnumDisplayMonitors` (`\\.\DISPLAYn`, logical rectangles by the X11 rule, `x11/dpi.rs`), surfaces are placed with `x11/geometry.rs` in their monitor's logical units, and `WM_DPICHANGED` and `WM_DISPLAYCHANGE` lay them out again; every window is excluded from capture (`WDA_EXCLUDEFROMCAPTURE`, `WDA_MONITOR` before Windows 10 2004), except with `IWR_WIN32_SHOW_IN_CAPTURE=1`, a switch for evidence runs that leaves the windows visible to screen captures; `Settings::fonts` and `LoadFont` load into iced's font system. The loop is a Win32 message pump (`MsgWaitForMultipleObjectsEx`); `IcedProxy` gained an optional waker that posts a message to the backend's hidden window, so actions from other threads wake it.
- Evidence: docs/phase3/win32-backend.md.

## The seventh patch: an AppKit backend

macOS needs a backend too (ADR 0002), and iced_layershell gets it the way Windows got one; layershellev does not change.
- **`Backend::AppKit`** (`settings.rs`) runs `src/appkit/` from `Daemon::run` on macOS.
- **`src/appkit/`** is the S6 and S8 recipe (docs/spikes/S6-appkit.md, spike S8; docs/surface-api.md "Phase 4"): every surface is a borderless `NSPanel` with `.nonactivatingPanel` from creation, never main, at level 1000 on the top and overlay layers, with the collection behaviour `canJoinAllSpaces | canJoinAllApplications | fullScreenAuxiliary | stationary | ignoresCycle`, shown with `orderFrontRegardless`, in an accessory app that only a click on a sheet activates. Its content view hosts a `CAMetalLayer` (transparent, sRGB colour space, `contentsScale` set by the backend, which wgpu-hal does only for layers it makes) that wgpu draws into, in a `Bgra8Unorm` surface while iced's `web-colors` is on (an sRGB format would encode its colours twice), on Metal with `CompositeAlphaMode::PostMultiplied`, the transparent mode Metal offers (`gpu.rs`, its own instance as on Win32). Keyboard-less surfaces never become key and ignore the mouse; an input region is one empty non-activating proxy panel per rectangle, one level above; a surface that takes keys is the same panel with `canBecomeKey`, which a click makes key; that click also activates our app (S6), so when the sheet closes or hides while ours is active, the backend hands the activation back to the app that was frontmost before ours (an `NSWorkspace` activation observer keeps a short history; `yieldActivationToApplication:` plus `activateFromApplication:options:`, the cooperative activation of macOS 14 and later), the Win32 rule. A surface with no named output goes on the screen of the frontmost other app's frontmost window (`CGWindowListCopyWindowInfo`), else the first screen. Outputs are `NSScreen`s named by display UUID in global top-left points (y flipped against the first screen), placed on `frame` or `visibleFrame` with `x11/geometry.rs`; `viewDidChangeBackingProperties` and screen-parameter changes lay surfaces out again at the new scale. Every panel has `sharingType = .none` except with `IWR_APPKIT_SHOW_IN_CAPTURE=1`, the evidence switch; on macOS 26.6 that kept it out of `screencapture` and of a ScreenCaptureKit screenshot, but Apple documents it for CGWindowList captures only, so `iwr_surface` reports `NotExcluded`. The loop is the backend's own `nextEventMatchingMask` pump with the next redraw as its deadline; the `IcedProxy` waker posts an application-defined event, which `postEvent:atStart:` allows from any thread.
- Evidence: docs/phase4/appkit-backend.md.

## How it is wired in

The root `Cargo.toml` has:

```toml
[patch."https://github.com/kora-desktop/exwlshelleventloop.git"]
layershellev = { path = "third_party/layershellev" }
iced_layershell = { path = "third_party/iced_layershell" }
```

## Removing this copy

Push the patch to the fork, delete both vendored directories and their `[patch]` entries, then run `cargo update -p iced_layershell -p layershellev`.
