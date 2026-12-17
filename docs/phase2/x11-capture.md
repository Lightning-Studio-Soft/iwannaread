# X11 capture: `X11Capture`

ROADMAP Phase 2, "Capture: XComposite window pixmap; XShm root crop with masking". `iwr_capture::X11Capture` reads a game window (or a monitor) on an X11 session as a `CaptureSource`, so the pipeline reads games there the way it does on Wayland. This report covers what was built, how it was tested, and what it cannot see.

Evidence: [`docs/verification/phase2/x11-capture/`](../verification/phase2/x11-capture/), written by `scripts/e2e/x11-capture.sh` (41 checks, [`results.json`](../verification/phase2/x11-capture/results.json), load average in [`loadavg.txt`](../verification/phase2/x11-capture/loadavg.txt)).

## What was built

| Piece | Where | What it does |
|---|---|---|
| `X11Capture`, `X11CaptureStats`, `x11_session()` | `crates/capture/src/linux/x11/mod.rs` | The backend. `x11_session()` is `DISPLAY` set and no Wayland display. |
| MIT-SHM segment | `crates/capture/src/linux/x11/segment.rs` | A sealed memfd mapped read-only and attached with `ShmAttachFd`; grows only when a larger crop is asked for. |
| Masks | `crates/capture/src/linux/x11/mask.rs` | Our windows as crop-local rectangles, damage inside them dropped, the pixels painted black. |
| X11-session geometry | `crates/capture/src/linux/geometry/xwayland.rs` | The existing XWayland provider, extended: with no Wayland outputs the outputs are the RandR monitors and logical = root pixels / Xft scale; `x11:0x…` handles name a window directly. Not a second geometry path. |
| Backend choice | `crates/capture/src/lib.rs` (`default_backend`), `crates/pipeline/src/capture.rs` (`open_x11`) | `CaptureChoice::Auto` picks X11 on an X11 session; `Output` there is the X11 root crop; new `CaptureChoice::X11` (`run --capture x11`). The window is chosen as for ext-image-copy-capture (`find_window`, now over `dyn CaptureSource`). |
| Probe | `tools/capture-probe` | `list`/`window`/`output --backend x11`, `--mask-pid`, `--own-window X,Y,W,H[,RRGGBB]` (a flat override-redirect window of the probe's own). |
| Pipeline without the overlay | `crates/pipeline/examples/live.rs` | The real pipeline against a live window, acting as the overlay (echoes the area, logs every command). |
| Session script | `scripts/x11/session.sh` | Xvfb (`-noreset`, Composite, DAMAGE, MIT-SHM, RANDR, X-Resource, white root) plus openbox, optional `Xft.dpi`. Refuses `:0` and used displays. |

### How a frame is made

- **Window mode:** `RedirectWindow` (automatic; `BadAccess` means a compositing manager already did, which is fine), then `NameWindowPixmap`. The pixmap is named again after a resize, a map, a reparent or a failed read; it includes the border, so the content starts at (bw, bw). A covered window keeps drawing into its pixmap, so the capture still sees it. Unmapped: idle repeats of the last frame, no reads. Destroyed: the source stops.
- **Output mode:** the root window cropped to the first (or named) RandR monitor. This process's windows (and the WM frames holding them) are found by pid through X-Resource `QueryClientIds` (fallback `_NET_WM_PID`) and painted black (`MASK_PIXEL`). `excludes_overlays()` is true for windows, false for outputs, because masking an overlay out also hides the text under it.
- **Change detection:** DAMAGE (`NON_EMPTY`) plus `DamageSubtract` into an XFixes region and `FetchRegion`, so frames carry exact damage rectangles; damage only inside masks or outside the region delivers nothing. The pacer delivers idle repeats when nothing changed.
- **Pixels:** one `ShmGetImage` of only the crop into the segment, read once by `Transform::Normal.read_region` into a `FramePool` buffer; `GetImage` when MIT-SHM is missing. 32-bit LSB-first visuals map to BGRx/BGRA/RGBx/RGBA. Steady state allocates no pixels: `an_x11_frame_allocates_no_pixels_in_steady_state_and_reads_only_the_crop` in `crates/capture/tests/copies.rs` (< 4 KB a frame, the same bound as the other paths).
- **Geometry:** `FrameGeometryTracker` with the XWayland provider on a background thread (250 ms). On an X11 session the scale is `Xft.dpi / 96` from the root's `RESOURCE_MANAGER`, what the overlay scales by, and updates when the property changes.

## Tests

Unit tests: Xft scale parsing, `x11:` handles, X11-session coordinates (`linux::geometry::xwayland`), masks (`linux::x11::mask`), the allocation bound (copies.rs).

Live, `nix develop -c scripts/e2e/x11-capture.sh 280` after `cargo build -p iwr-capture-probe -p iwr-stimulus -p iwr-minigames --bins` and `cargo build -p iwr-pipeline --example live`. Display :280 is 1600×1000 at Xft.dpi 96, :281 2400×1600 at Xft.dpi 192, both Xvfb + openbox. "Equals the screen" means `iwr-capture-probe compare` found 0 differing pixels against the root screenshot (`import -window root`) cropped to the capture's reported geometry, leaving out the stimulus's 16-px tick-strip rows, which change between the two shots.

| Image | What it proves |
|---|---|
| [`01-window.png`](../verification/phase2/x11-capture/01-window.png), [`01-root.png`](../verification/phase2/x11-capture/01-root.png) | Window capture of `iwr-stimulus` (800×500, no WM decoration) equals the screen at the reported geometry, logical (400, 257, 800, 500): 0 differing pixels ([`01-compare.txt`](../verification/phase2/x11-capture/01-compare.txt)). Source kind `window`, `excludes_overlays` true. |
| [`02-moved.png`](../verification/phase2/x11-capture/02-moved.png) | After `xdotool windowmove`, the geometry moved and the capture equals the screen there (0 differing). |
| [`03-resized.png`](../verification/phase2/x11-capture/03-resized.png) | After a resize to 640×400 the frame is 640×400 (pixmap named again) and equals the screen (0 differing). |
| [`04-root-covered.png`](../verification/phase2/x11-capture/04-root-covered.png), [`04-covered.png`](../verification/phase2/x11-capture/04-covered.png) | Another window covers the game on screen (the screen differs in 244,081 of 245,760 px), yet the capture is the uncovered game: 0 differing from the capture before the cover. |
| [`05-root-unmapped.png`](../verification/phase2/x11-capture/05-root-unmapped.png) | The game unmapped: the screen shows only the root. The long session delivered only idle repeats meanwhile (check `follow-idle-while-unmapped`). |
| [`06-remapped.png`](../verification/phase2/x11-capture/06-remapped.png) | Mapped again: a full-damage frame, equal to the screen (0 differing). |
| [`07-root-unmasked.png`](../verification/phase2/x11-capture/07-root-unmasked.png), [`07-output-masked.png`](../verification/phase2/x11-capture/07-output-masked.png) | Output mode with two of "our" windows on top: the probe's own magenta override-redirect window, and a stimulus "Overlay stand-in" (another process, masked through `--mask-pid`) with its openbox frame. Both are black in the capture; the magenta and the stand-in show on screen and in a control capture without masks. Outside the masks the capture equals the screen (0 differing in 0,600 1000×400). `masks_last` 2, `excludes_overlays` false, geometry the whole output. Probes: [`07-probes.txt`](../verification/phase2/x11-capture/07-probes.txt). |
| [`08-novel.png`](../verification/phase2/x11-capture/08-novel.png) | A mini game (`iwr-novel --autoplay`, 960×600) through window capture: not blank, 0 differing from the screen. |
| [`09-hidpi.png`](../verification/phase2/x11-capture/09-hidpi.png) | At Xft.dpi 192 the window is 1600×1000 root pixels and the frame is too; scale [2, 2], logical = root pixels / 2 ([`09-hidpi.json`](../verification/phase2/x11-capture/09-hidpi.json)). |
| [`10-pipeline-window.png`](../verification/phase2/x11-capture/10-pipeline-window.png) | The window the pipeline read. `examples/live --capture auto` (window `Any`, dialogue region, PP-OCRv6, echo translator) chose X11 capture and this window by itself, took its geometry from the X11 provider, and read `今日は雨が降っています` with speaker `葵` exactly ([`10-pipeline.overlay.jsonl`](../verification/phase2/x11-capture/10-pipeline.overlay.jsonl), [`10-pipeline.pipeline.jsonl`](../verification/phase2/x11-capture/10-pipeline.pipeline.jsonl)). |

One 26 s window session (30 fps cap, stimulus animating at 5 fps) followed the game through 02–06: [`follow-frames.jsonl`](../verification/phase2/x11-capture/follow-frames.jsonl), [`follow-summary.json`](../verification/phase2/x11-capture/follow-summary.json), event times in [`follow-times.json`](../verification/phase2/x11-capture/follow-times.json). 128 frames, 125 with damage, 0 frames whose pixels changed without damage covering it (`damage_misses`), 3 pixmap namings (start, resize, map), 0 failed reads, frames of both sizes, new ticks while covered. Tick to delivered frame: p50 21 ms, p95 81 ms, max 193 ms, at load average 25–45 on the shared machine (an earlier run at similar load: p50 5 ms, p95 23 ms).

## What it cannot see, and what is not verified

- **GNOME and other Wayland desktops:** XWayland's X server knows only X11 clients. Wayland-native windows are not in its tree and its root holds no picture of them, so window capture lists only XWayland games and output mode would show black where Wayland windows are. `default_backend` and `CaptureChoice::Auto` pick X11 only when there is no Wayland display; the portal stays the path on GNOME. `--capture x11` there can still read an XWayland game; that was not tested in this lane.
- **`iwannaread run` on an X11 session** works since the X11 overlay landed: `scripts/e2e/x11-run.sh` reads a fullscreen game window through this capture and draws the translation (docs/phase2/x11-overlay.md, 27/27).
- **Real compositing managers** (picom, KWin X11, Mutter X11), real GPUs and GL/Vulkan games: only Xvfb + openbox here. With a compositing manager `RedirectWindow` gets `BadAccess`, which is handled, but not exercised.
- **Multiple monitors:** output mode crops the first or named RandR monitor; only one-monitor Xvfb was run.
- **Visuals other than 32-bpp LSB-first** are rejected with an error rather than converted.
