# 0001: The X11 overlay is a backend inside iced_layershell

2026-12-02 · Accepted

## Context

Work on the Linux X11 backend started. ROADMAP Phase 2 has "X11 backend in iced_layershell", and its ground rules say the overlay runs on iced_layershell everywhere: other platforms are backends behind its surface API, never winit.

The overlay (`crates/app/src/overlay.rs`, about 4,300 lines) is an iced_layershell daemon. It opens its surfaces with `Message::layershell_open(NewLayerShellSettings)` (anchors, margins, size, layer, keyboard interactivity, output), sets input regions with `SetInputRegion`, closes surfaces with `RemoveWindow`, and learns the monitors from `output_layout_subscription`. S1 (`docs/spikes/S1-gnome-xwayland.md`) settled the X11 window recipe; S7 (`docs/spikes/S7-win32-iced.md`) drove iced_wgpu through iced_runtime's `UserInterface` on a raw window with no winit.

## Decision

The X11 backend lives in the vendored iced_layershell (`third_party/iced_layershell/src/x11/`, patch `patches/exwlshelleventloop/0004-x11-backend.patch`). `Settings::backend = Backend::X11(X11Settings)` makes `daemon(..).run()` run the same program on X11 instead of Wayland:

- the same `Program`, messages, `to_layer_message` actions and subscriptions, so the app's UI code does not fork. The app only chooses the backend (`overlay::use_backend`, from `iwr_surface::detect`);
- each `NewLayerShell` becomes a depth-32 ARGB window built from the S1 recipe, placed from its anchors, margins and size on the RandR monitor's root rectangle, rendered at `Xft.dpi / 96`;
- `SetInputRegion` becomes the XShape input shape; on Mutter a region that grows on a mapped window is applied by withdrawing and re-mapping it (S1);
- rendering is iced_wgpu on that visual, driven through `UserInterface` as in S7, with the daemon's event loop replaced by an x11rb one;
- an override-redirect mode (`X11Settings::override_redirect`; by default everywhere but Mutter) re-raises the overlay over a focused fullscreen window, for window managers that stack such a window above `_NET_WM_STATE_ABOVE` (Openbox does: `docs/phase2/x11-overlay.md`).

One API change was needed: `ActionCallback` (an input or blur region) was only a closure over a `wl_region`, which an X11 backend cannot call. `ActionCallback::from_rects` now keeps the rectangles as well; `iwr_surface::wayland::input_region_callback` builds regions with it. The Wayland path sends the same `wl_region` requests as before.

No strong reason was found against keeping the backend behind iced_layershell's API.

## What it rules out

- winit for the overlay on X11 (and any second copy of the overlay's UI written for X11).
- tiny-skia or any software path for the overlay: without per-pixel alpha it paints the game black. The backend refuses to start without a 32-bit TrueColor visual, and warns when no compositing manager runs (the ARGB window is then shown opaque).
- An X11-only surface API in the app: X11 reads the same layer-shell settings, so Wayland semantics stay the reference until the surface API is frozen.
- Pushing to the playtron-os fork: the backend is a vendored patch until the fork takes it.
