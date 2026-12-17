# Layer-shell overlay, headless CI, no-panic and cross-platform build (Phase 0)

**Verdict: pass.** The real overlay binary (`iwannaread overlay`, iced_layershell on the playtron-os forks) works on five layer-shell compositors. It renders above a fullscreen game, passes clicks through in Reading mode, takes them only on the panel in Arrange mode, drags client-side, covers the game's dialogue box, and never takes keyboard focus. All 18 automated checks pass on every compositor. The first four also pass with no GPU at all (the CI configuration); Hyprland cannot run without one.

| Compositor | Version | Checks (GPU) | Checks (no GPU, CI mode) |
|---|---|---|---|
| COSMIC (cosmic-comp, nested on Xvfb) | 1.9.0 | 18/18 | 18/18 |
| niri (nested on Xvfb) | 26.04 | 18/18 ¹ | 18/18 |
| KDE (KWin, nested on Xvfb) | 6.7.5 | 18/18 | 18/18 |
| sway (headless) | 1.12 | 18/18 | 18/18 |
| Hyprland (nested in headless labwc) | 0.56.2 | 18/18 ² | cannot run ² |

- ¹ Nested niri renders with llvmpipe and cannot import dmabufs from GPU clients, so clients use software GL there. This is a harness limit, not a product one.
- ² Hyprland runs nested in a headless labwc 0.20.2 on the GPU render node, under bwrap with `/dev/input` and the DRM card hidden; see [Hyprland](#hyprland). Its Wayland backend needs dmabuf on a render node from the host, so there is no software mode.

![Overview: four compositors × four states](../verification/phase0/overlay/overview.png)

![Hyprland: the same four states](../verification/phase0/overlay/hyprland-overview.png)

## What each check proves

`scripts/e2e/overlay.sh <compositor> <display> <out>` starts an isolated compositor and a fullscreen fake visual novel (`tools/stimulus`), then the overlay. It drives real input and asserts on both apps' own input logs, the overlay's status (`iwannaread ctl status`), and pixels.

| Check | How |
|---|---|
| `backend_is_layer_shell`, `starts_in_reading_mode`, `reading_input_region_empty` | `ctl status` JSON |
| `game_visible_through_overlay` | Pixel probe: the game's gradient (luma 148) shows through the overlay's transparent area |
| `panel_backplate_drawn` | Pixel probe: the panel's backplate (luma 39) is darker than the game beside it (luma 78) |
| `reading_click_reaches_game`, `reading_click_not_seen_by_overlay` | A click on the panel lands in the game's log, not the overlay's |
| `keys_reach_game_while_reading`, `overlay_gets_no_keys_while_reading` | Typed keys land in the game's log; the overlay saw 0 |
| `arrange_input_region_is_panel` | `ctl arrange` → status input region = panel rect |
| `arrange_click_taken_by_overlay`, `arrange_click_not_seen_by_game` | The same click now goes to the overlay only |
| `drag_moved_panel_x/y`, `drag_click_not_seen_by_game` | Press, move by +180/+120 in 6 steps, release; the panel moved by that much; the game saw nothing |
| `keys_reach_game_while_arranging`, `overlay_gets_no_keys_while_arranging` | Focus still never moves while arranging |
| `reading_again_click_reaches_game` | `ctl read` restores click-through |

The four screenshots per compositor are `01` Reading, `02` Arrange chrome, `03` after the drag and `04` Cover. I inspected every one; the overview above shows the first 16 and the Hyprland image the other 4.

**Finding: Cover needs an opaque fill.** In `04-cover-dialogue-box.png` the game's Japanese is faintly visible through the 58% backplate. Cover mode must use the sampled, opaque fill from the design (Phase 2), not the reading backplate.

## Bugs found and fixed by the evidence

- **The overlay painted the game black on niri and KWin** in the first run, while all checks passed. The cause was the `ICED_BACKEND=tiny-skia` software fallback: softbuffer presents `XRGB8888` without alpha. The fix is never to use tiny-skia for the overlay. The two pixel probes were added so this can't pass silently again.
- **The drag left the panel at (0,0).** iced_layershell reports the initial size in `window::Event::Opened`, not `Resized`. The surface size stayed 0×0, so every move clamped to the origin. Fixed in `crates/app/src/overlay.rs`.
- **Clicks arrived without a position** ("mouse hasn't entered"). The compositor re-picks the surface under the pointer only on motion. The test now nudges the pointer before pressing, as a real user always moves first.
- **Snapping also centred vertically**, against the design (horizontal centre only). A unit test caught it; it's fixed.

## No panic without layer-shell

`scripts/e2e/no-panic.sh 109 <out>` runs on Weston, which has no layer-shell. Evidence: `docs/verification/phase0/no-panic/weston-no-layer-shell.txt`.

- Normal startup detection refuses with a reason (`iwannaread probe` → `backend: null`, exit 3).
- With detection bypassed (`IWR_FORCE_LAYER_SHELL=1`), the **unpatched** fork panicked at `iced_layershell/src/multi_window.rs:156` (`.expect("Cannot create layershell")`). The layershellev patch alone was not enough.
- With both vendored patches (layershellev and iced_layershell), it returns `overlay failed: the application window could not be created`, exits 1, and never panics.
- Patch for the fork: `patches/exwlshelleventloop/0001-return-error-without-layer-shell.patch` (applies cleanly to rev `04047ad`).

## Headless Linux CI

`IWR_E2E_SOFTWARE=1 scripts/e2e/overlay-all.sh` runs the whole matrix with no GPU: nested compositors on Xvfb/llvmpipe, sway with pixman, all clients on software GL. It passes 18/18 everywhere (`docs/verification/phase0/headless-ci/`). `.github/workflows/nightly.yml` runs exactly this, and actionlint finds no problems. **It has not run on GitHub yet**, because the repository has no remote.

## Windows and macOS builds of the forks

`cargo check --target x86_64-pc-windows-msvc` and `--target aarch64-apple-darwin` of every portable crate, including `iwr-ui`, pull in the playtron-os iced and wgpu forks.

- **They failed at first.** The fork's `iced_winit/src/clipboard.rs:221` uses `clipboard::Error::ClipboardNotSupported`, which does not exist, on every non-Linux target. Nobody had built the fork for Windows or macOS.
- Fixed with a one-line patch (`patches/iced/0001-iced_winit-fix-non-linux-clipboard.patch`, vendored in `third_party/iced_winit`). Both targets now type-check (`docs/verification/phase0/ci/cross-check-*.txt`).
- This is type-checking only. Linking and running on real Windows and macOS is CI tier 1's `native` job and Phase 3/4.

## Harness lessons (also in agent-notes/testing.md)

- Every session gets a private D-Bus (minimal config; the NixOS `session.conf` never answers `Hello`) and no system bus.
- **Before that isolation existed, a nested KWin reached the real logind session and ran its screen locker.** The real session (11) shows `LockedHint=yes`. It is unknown whether that was the nested locker or the real session locking itself while idle. It was left untouched: `loginctl unlock-session` would unlock the real lock screen.
- KWin ignores X input forwarded into its nested window. Tests drive it through `org_kde_kwin_fake_input` (`tools/wl-input`), registered via a `.desktop` file and `kbuildsycoca6`.
- Headless sway has no input devices; `swaymsg seat … cursor` silently does nothing for clients. `wtype` loses the first key. `tools/wl-input` keeps one virtual pointer and keyboard alive for the whole run.
- Wait for a real client round-trip (`wayland-info`), not just the socket: KWin resets early connections.

## Reproduce

```sh
nix develop -c cargo build --workspace
nix develop -c scripts/e2e/overlay-all.sh                 # GPU mode → docs/verification/phase0/overlay
IWR_E2E_SOFTWARE=1 nix develop -c scripts/e2e/overlay-all.sh docs/verification/phase0/headless-ci
nix develop -c scripts/e2e/overlay.sh hyprland 150 docs/verification/phase0/overlay/hyprland   # also part of overlay-all.sh (GPU mode)
nix develop -c scripts/e2e/no-panic.sh 109 docs/verification/phase0/no-panic
```

## Hyprland

Run on 2026-10-08: `scripts/e2e/overlay.sh hyprland 150 docs/verification/phase0/overlay/hyprland` passes **18/18** ([results](../verification/phase0/overlay/hyprland/results.json), [log](../verification/phase0/overlay/hyprland.log)).
- I inspected all four screenshots. The game shows through the overlay in each one.
- The pixel probes read the same values as on sway: game luma 148, backplate 39, game beside the panel 79.
- Cover shows the game's Japanese faintly through the backplate, as on every other compositor.

How the harness runs it (`scripts/nested/session.sh start hyprland`):
- **No headless mode.** Hyprland 0.56.2 has no headless-only mode. aquamarine's headless backend has no DRM fd, so without a DRM session or a Wayland host it has no allocator.
- **Host.** labwc 0.20.2 (wlroots 0.20.2), headless, gles2 on `/dev/dri/renderD128`. It is the first host tried that offers both `xdg_wm_base` v6 and `zwp_linux_dmabuf_v1` v4.
- **Isolation.** Hyprland runs under `bwrap --dev-bind / / --tmpfs /dev/input --tmpfs /dev/dri --dev-bind /dev/dri/renderD128 /dev/dri/renderD128`. libseat may only try a seatd socket that does not exist. It has the usual private bus and no system bus. While running it holds only the render node ([session facts](../verification/phase0/overlay/hyprland-session.txt)).
- **Two aquamarine 0.15.1 bugs need workarounds** ([attempts, traces and logs](../verification/phase0/overlay/hyprland-attempts.txt)):
  1. **No output on a quiet host.** aquamarine flushes its host connection only when the host sends something. A headless host with no input devices never does, so Hyprland never gets its output. The harness wakes it once with a short-lived virtual keyboard on the host.
  2. **Buffer before configure.** aquamarine announces its output in the same dispatch that first sends the output's initial commit. Hyprland then attaches a buffer before the host's first configure arrives. wlroots disconnects it for that (`xdg_surface.unconfigured_buffer`), and Hyprland then spins at 100% CPU. The harness starts with `WAYLAND-1` disabled, waits for the configure, then enables the output with `hyprctl reload` (`hyprctl keyword` never applies with no output enabled).
- **Output size.** Hyprland sizes its output to whatever the host configures, and aquamarine reads 0x0 as 1280x720. So labwc's output is set to 1280x800 and labwc fullscreens Hyprland's window.
- **Input and screenshots.** `iwr-wl-input` connects to Hyprland itself (wlr virtual pointer and keyboard). `grim` captures through Hyprland's own screencopy. A capture of the same frame through the host differs in 0 pixels.
- **Config.** Lua. With a `.conf`, 0.56 shows a deprecation notification over the screen.
- **Limits.**
  - No software (no-GPU) mode.
  - Hyprland's event socket path is one byte too long under the harness's runtime dir, so event-stream tests cannot run here. `hyprctl` works.
  - `IWR_HYPR_XWAYLAND=1` adds XWayland, on an abstract socket. S5 used it for geometry; every source passes on Hyprland ([S5](S5-wayland-window-geometry.md)).
