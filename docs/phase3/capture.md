# Phase 3: capture on Windows

`iwr-capture` captures on Windows the way it does on Linux. `default_backend()` returns
`WindowsCapture` there, and the pipeline's generic capture path builds there too. Code:
`crates/capture/src/windows/`. The rules an agent needs are in agent-notes/capture.md
"Windows capture".

## What was built

| Part | File | What it does |
|---|---|---|
| Window capture | `windows/wgc.rs` | Windows.Graphics.Capture per HWND (`IGraphicsCaptureItemInterop::CreateForWindow`): a free-threaded pool of two BGRA buffers, no yellow border, no cursor. The pool is recreated when the content size changes, and capture ends when the item closes. The client area is cut out of the DWM frame on the GPU, so frames are content-only, as with ext-image-copy-capture. A borderless game is the whole frame. |
| Monitor capture | `windows/wgc.rs`, `windows/dxgi.rs` | WGC per HMONITOR. DXGI desktop duplication on the adapter that owns the output is the fallback: it is used when WGC is missing or refuses, or when it is forced (`MonitorBackend::Dxgi`). DXGI frames carry the output's rotation as `Transform`. Duplication is recreated after `ACCESS_LOST`. |
| Frames | both | `Frame::source` is `Window` or `Output`, and `Frame::geometry` the global logical rectangle and scale. `excludes_overlays()` is true: the overlay sets `WDA_EXCLUDEFROMCAPTURE`, which both APIs honour (S7). Damage is exact, from comparing each frame with the last one; unchanged frames come out as idle frames from the `Pacer`. |
| Clock | `clock.rs` | WGC `SystemRelativeTime` (100 ns QPC) and DXGI `LastPresentTime` (QPC ticks) are mapped onto `clock::monotonic_now`. |
| Picker and geometry | `windows/win32.rs` | `list_windows()` lists visible, uncloaked, owned-by-no-one, titled windows that are not tool windows and not our own. `Win32WindowProvider` is the `GeometryProvider` (`detect_provider()` on Windows). The WGC session polls the window every 50 ms and returns an idle frame with the new geometry after a move, a resize, a monitor change or a minimise. A minimised window's geometry is `None`. |
| Maths | `windows/maths.rs` | The platform-free half: logical layout, unit conversion, the client crop, damage and handle strings. It is compiled and tested on every OS. |
| Pipeline | `crates/pipeline/src/capture.rs` | On Windows (and macOS), `auto` and `output` open `default_backend()`; `card` opens the card. The Linux sources (portal, ext-image-copy, X11) stay Linux-only. `window_at` works on Windows. |
| Probe | `tools/capture-probe/src/win.rs`, `tools/capture-probe/windows/` | `iwr-capture-probe list / monitors / window / output / follow` on Windows, and the desktop harness below. |

### Coordinates

Every Win32 query runs Per-Monitor V2 aware, so rectangles are physical pixels. Logical
units follow the X11 rule:

- A monitor's logical origin is its physical origin divided by the smallest scale of all
  monitors.
- Its logical size is its physical size divided by its own scale.
- A window converts with its own monitor's scale, through the same formula as
  `iwr_surface::output::physical_to_logical`.

The Win32 overlay must lay out monitors with the same rule, or its boxes land offset on a
mixed-DPI desktop.

On the test PC that gives:

- The primary monitor: 3840x2160 at scale 1.75, logical `[0, 0, 2194.3, 1234.3]`.
- The second monitor: 2560x1440 at scale 1.0 to its right, logical `[3840, 0, 2560, 1440]`.

## Tests

### Unit tests

- **Linux:** `nix develop -c cargo test -p iwr-capture -p iwr-pipeline` passes. Its 11
  `windows_maths` tests are the Windows maths, compiled for Linux.
- **Wine:** `nix develop .#windows -c cargo test --target x86_64-pc-windows-gnu -p iwr-capture`
  passes (71 tests). Nothing in the unit tests opens a capture: WGC needs a desktop session,
  and neither Wine nor a session-0 SSH login has one.
- **Natively on the Windows PC:** `IWR_WIN_HOST=… scripts/windows/sync.sh test -p iwr-capture -p iwr-pipeline`
  passes (iwr-capture 71, iwr-pipeline 74 + 33 + 1, 1 ignored). That includes
  `default_backend_on_windows_is_wgc_and_excludes_overlays`. Log:
  [`native-tests.log`](../verification/phase3/capture/native-tests.log).

### Desktop run on a real Windows 11 PC

The run used Windows 11 build 26300 with two monitors at different scales and an AMD iGPU
plus an NVIDIA dGPU. Command, from Linux:

```sh
IWR_WIN_HOST=<user@host> nix develop -c tools/capture-probe/windows/run.sh .cache/wincap/run3
```

`run.sh` builds the probe, the S6 test game (`iwr-w32-game`) and the S7 overlay on the PC. It then runs
`tools/capture-probe/windows/desktop.ps1` in the logged-in desktop through
`spikes/win32-overlay/scripts/windows-session.ps1`, fetches the results, and redacts:

- window titles that are not the test's;
- the user folder, which becomes `%USERPROFILE%`.

`desktop.ps1` refuses to start unless the desktop has been idle for 60 s. Before it saves
any monitor PNG, `iwr-w32-probe covered` must show that only the test's windows are on that
monitor. The fullscreen part runs on the first monitor where no window that isn't the
test's stays on top.

Result of run 3 (the second monitor): **30 checks passed, 0 failed**
([`checks.txt`](../verification/phase3/capture/checks.txt), the run's
[`summary.txt`](../verification/phase3/capture/summary.txt),
[`driver.log`](../verification/phase3/capture/driver.log)). The probe's raw output is in
`cap-*.json` and `follow.jsonl` next to them.

| Evidence | What it proves |
|---|---|
| [`01-window-capture.png`](../verification/phase3/capture/01-window-capture.png) | A WGC window capture of the windowed test game: 936x536, exactly the client area in physical pixels (window 960x600 at scale 1.75), with no title bar or border. The dark strip with the game's white status text starts at pixel 0,0. `cap-window.json` shows centre pixel 40,120,200 exactly, (5,5) is the strip's 10,20,40, and the logical rectangle is the client area divided by 1.75. The two bottom corners are dark: Windows 11 rounds the window's corners, and the client area includes them. |
| `follow.jsonl`, `cap-follow.json` | The geometry follows the window. After a 200,120 px move, a frame with the moved logical rectangle (200/1.75, 120/1.75) arrived in 63 ms. A resize to 800x500 gave 776x436 frames and the new logical size in 17 ms. Minimised, frames keep coming with no geometry. Restored, the old place came back in 14 ms. Moved to the second monitor, the geometry named that monitor at scale 1.0 in 20 ms. There the last frame was 779x459 while the client was 784x461 (the window resized itself for the new DPI after the last frame WGC delivered), so the geometry gave scale 0.99: frame pixels over the logical size, which still maps that frame's pixels to the right place. Moved back, it showed 1.75 again. Every frame's centre stayed the game's colour. |
| [`02-monitor-wgc.png`](../verification/phase3/capture/02-monitor-wgc.png), [`02-monitor-dxgi.png`](../verification/phase3/capture/02-monitor-dxgi.png) | A crop (400x240 around the centre) of a 2560x1440 monitor capture by WGC and by DXGI duplication, with the fullscreen test game on that monitor. Both are the game's solid colour; the two files are byte-identical. `cap-monitor-*.json`: the frame is the monitor's physical size, its geometry the monitor's logical rectangle at scale 1.0, and the corner pixel is the game's strip. |
| [`03-overlay-none-wgc.png`](../verification/phase3/capture/03-overlay-none-wgc.png) (and `-dxgi`, identical) | The control run. With the S7 overlay's capture affinity off, a monitor capture shows the overlay's panel, text and orange grip over the game: both APIs see it when it is not excluded. |
| [`03-overlay-exclude-wgc.png`](../verification/phase3/capture/03-overlay-exclude-wgc.png) (and `-dxgi`, identical) | The same crop with `WDA_EXCLUDEFROMCAPTURE`: only the game's colour. At the panel, grip, text block and a transparent point, both APIs read 40,120,200 exactly (`cap-overlay-exclude-*.json`). This is why `excludes_overlays()` is true. |
| [`04-window-under-overlay.png`](../verification/phase3/capture/04-window-under-overlay.png) | A WGC window capture of the fullscreen game while the overlay (affinity off) is up: only the game. A window capture never contains other windows. |

Captures show only the test's windows: the game, the S7 overlay, and the picker list (which
names only `GAME…` windows and counts the rest).

## Failures on the way

- **Run 1.** A window that isn't the test's stayed on top of the primary monitor, so the
  harness refused to take monitor captures there. The fullscreen part now tries the other
  monitor first.
- **Run 1, clock check.** The check measured the age of the *last* frame. That frame is an
  idle repeat, which keeps its content's present time, so it was 2 s old. The check now
  uses the first frame, which was presented under a second before delivery.
- **Run 2.** PowerShell variable names ignore case, so the new monitor-index variable `$F`
  was the frame variable `$f`. The script now names it `$FI`.

## Run 5: the primary monitor, and a busy desktop (25 of 30)

A repeat on commit 11608432 (the harness unchanged in what it checks)
failed 5 checks
([`run5-primary-monitor/checks.txt`](../verification/phase3/capture/run5-primary-monitor/checks.txt)).
A window that is not the test's stayed over the second monitor, so the fullscreen part ran on
the primary one: 3840x2160 at scale 1.75, on the other GPU.

- **DXGI's colours are wrong on that monitor; WGC's are exact.** The game's 40,120,200 comes
  back from duplication as 71,198,255, every channel about 2.7 to 3 times brighter in linear
  light ([`03-overlay-none-dxgi.png`](../verification/phase3/capture/run5-primary-monitor/03-overlay-none-dxgi.png)
  against [`03-overlay-none-wgc.png`](../verification/phase3/capture/run5-primary-monitor/03-overlay-none-wgc.png),
  the same moment). That is what an HDR (advanced colour) desktop gives when its SDR content
  is copied into BGRA8 without the SDR white level applied. The monitor's HDR setting was not
  read, so this cause is likely, not proven. Exclusion still holds:
  [`03-overlay-exclude-dxgi.png`](../verification/phase3/capture/run5-primary-monitor/03-overlay-exclude-dxgi.png)
  shows no overlay, only the brighter game colour. DXGI is only the fallback when WGC fails,
  but on such a monitor its frames would reach OCR too bright. The fix is
  `IDXGIOutput5::DuplicateOutput1` with an FP16 format, divided by the SDR white level, or
  refusing DXGI on an advanced-colour output. Not built.
- **Timing checks failed while the desktop was busy.**
  - The first window frame took 1066 ms to arrive (5 ms in run 3). It carried the content's
    present time from 3.4 s earlier: a GDI window that hasn't repainted keeps that time.
    The check's "under a second" bound assumes the game repainted recently. A sound check
    would bound the age by the time since the game started.
  - After the 200,120 move, the moved geometry came 695 ms later (63 ms in run 3), over the
    500 ms bound, in the only frame of the 1.5 s window. Why the 50 ms poll took that long was
    not found.
- Every geometry, size, follow, minimise, monitor-change and exclusion check passed again.
  The redaction in `run.sh` turned the user folder into `%USERPROFILE%` in every fetched file.

## Not checked

- Rotated monitors (DXGI's `Transform` comes from unit tests only), HDR or 10-bit desktops through WGC (DXGI on one: run 5)
  (frames are BGRA8; WGC converts them), and exclusive-fullscreen D3D9 or DX11 games. The
  test game is a GDI window, borderless when fullscreen.
- Windows 10. WGC needs build 1903 or later, and the borderless/cursor switches need 2004
  or later; on older builds `start` errors out for windows and falls back to DXGI for
  monitors.
- Window targets have no fallback when WGC is missing: there is no DXGI-crop path for a
  single window.
- The full app (`iwannaread run` on Windows) was not run. The overlay backend is another
  lane's work; this report covers `iwr-capture` and the pipeline's capture path.
- Why WGC delivered no frame at the new size within 1.5 s after the move to the other monitor: whether the test game repainted after its DPI resize was not logged.

## Could GitHub's hosted windows-2025 runners run WGC?

This was not tried on a runner. From the docs and reasoning:

- The unit tests above run there; they need no desktop.
- A real capture needs an interactive desktop session with a display adapter. Hosted
  runners have no GPU and no monitor. At best they have a basic display adapter, and
  `GraphicsCaptureSession::IsSupported()` must be checked
  ([Microsoft: screen capture](https://learn.microsoft.com/en-us/windows/apps/develop/media-authoring-processing/screen-capture)).
- Other projects report that the hosted runners appear to have no video support, and that
  Windows has no Xvfb equivalent
  ([io7m-com/xoanon#1](https://www.github.com/io7m-com/xoanon/issues/1)).
- DXGI duplication also needs an output attached to a desktop.

So treat desktop capture there as unavailable. A one-off job that runs
`iwr-capture-probe monitors` would settle it. A self-hosted Windows runner that runs in a
logged-in session can run `desktop.ps1` as is.
