# Phase 3: capture on Windows

`iwr-capture` captures on Windows the way it does on Linux. `default_backend()` returns
`WindowsCapture` there, and the pipeline's generic capture path builds there too. Code:
`crates/capture/src/windows/`. The rules an agent needs are in agent-notes/capture.md
"Windows capture".

## What was built

| Part | File | What it does |
|---|---|---|
| Window capture | `windows/wgc.rs` | Windows.Graphics.Capture per HWND (`IGraphicsCaptureItemInterop::CreateForWindow`): a free-threaded pool of two BGRA buffers, no yellow border, no cursor. The pool is recreated when the content size changes, and capture ends when the item closes. The client area is cut out of the DWM frame on the GPU, so frames are content-only, as with ext-image-copy-capture. A borderless game is the whole frame. |
| Monitor capture | `windows/wgc.rs`, `windows/dxgi.rs` | WGC per HMONITOR. DXGI desktop duplication on the adapter that owns the output is the fallback: it is used when WGC is missing or refuses, or when it is forced (`MonitorBackend::Dxgi`). DXGI frames carry the output's rotation as `Transform`. Duplication is recreated after `ACCESS_LOST`. On an HDR (advanced-colour) monitor it duplicates in FP16 and converts to 8-bit sRGB at the monitor's SDR white level ("HDR monitors" below). |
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

- **Linux:** `nix develop -c cargo test -p iwr-capture -p iwr-pipeline` passes. Its 20
  `windows_maths` tests (and 1 ignored, the conversion timing) are the Windows maths,
  compiled for Linux.
- **Natively on the Windows PC:** `IWR_WIN_HOST=… scripts/windows/sync.sh test -p iwr-capture`
  passes at f84fdc17: 80 passed, 1 ignored
  ([`run19-primary-monitor/native-tests.log`](../verification/phase3/capture/run19-primary-monitor/native-tests.log), taken
  in run 17; 78 at 32ae978a in
  [`run15-primary-monitor/native-tests.log`](../verification/phase3/capture/run15-primary-monitor/native-tests.log)).
  That includes `default_backend_on_windows_is_wgc_and_excludes_overlays`. Nothing in the
  unit tests opens a capture: WGC needs a desktop session, and neither Wine nor a session-0
  SSH login has one.
- History: before the HDR work, iwr-capture passed under Wine
  (`nix develop .#windows -c cargo test --target x86_64-pc-windows-gnu -p iwr-capture`, 71
  tests) and natively with iwr-pipeline (71, and 74 + 33 + 1 with 1 ignored;
  [`native-tests.log`](../verification/phase3/capture/native-tests.log)). Wine was not run again since.

### Desktop run on a real Windows 11 PC

The run used Windows 11 build 26300 with two monitors at different scales and an AMD iGPU
plus an NVIDIA dGPU. Command, from Linux:

```sh
IWR_WIN_HOST=<user@host> nix develop -c tools/capture-probe/windows/run.sh .cache/wincap/run3
# the fullscreen part on one monitor only (a run per monitor):
WINCAP_MONITOR=primary IWR_WIN_HOST=<user@host> nix develop -c tools/capture-probe/windows/run.sh .cache/wincap/run15
```

`run.sh` builds the probe, the S6 test game (`iwr-w32-game`) and the S7 overlay on the PC. It then runs
`tools/capture-probe/windows/desktop.ps1` in the logged-in desktop through
`spikes/win32-overlay/scripts/windows-session.ps1`, fetches the results, and redacts:

- window titles that are not the test's;
- the user folder, which becomes `%USERPROFILE%`.

`desktop.ps1` refuses to start unless the desktop has been idle for 60 s. Before it saves
any monitor PNG, `iwr-w32-probe covered` must show that only the test's windows are on that
monitor. The fullscreen part runs on the first monitor where no window that isn't the
test's stays on top, or only on the one `WINCAP_MONITOR` names.

The runs at the current code, 15 and 16, are in "Runs 15 and 16" below: every claim about
how capture behaves now rests on them.

#### Run 3 (history)

Run 3 was the first clean run. It ran 88990eb3 with changes not yet committed, a commit that
is gone since the branch was rebased; the code it ran has changed since (DXGI's FP16 path,
the clock check, frames in older buffers). What it showed is repeated by runs 15 and 16, so it
is kept as the first record, not as proof of the current code. The 0.99 scale in its follow
row is fixed: see "Frames in an older, smaller buffer".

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

All three causes are found and fixed; see "HDR monitors", "The first-frame clock check" and
"Run 5's slow move" below. Two statements in this section were wrong and are corrected there:
the first frame was not 3.4 s old, and the "move" time was the first frame's.

History: this run is on 11608432, a commit gone since the rebase, at the state before the
HDR work. A repeat on that commit (the harness unchanged in what it checks)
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
  refusing DXGI on an advanced-colour output. (Built since: "HDR monitors".)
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

## HDR monitors

The PC's primary monitor is HDR. `IDXGIOutput6::GetDesc1` reports its colour space as 12,
`DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020` (HDR10), 10 bits a colour, peak 455 nits. Windows
reports its SDR white level (`DISPLAYCONFIG_SDR_WHITE_LEVEL`) as 3000, that is 3.0 x 80 = 240
nits. The second monitor reports colour space 0 (sRGB), 8 bits.

On an HDR desktop DWM composes in FP16 scRGB: linear light, BT.709 primaries, 1.0 = 80 nits,
SDR content's white at the SDR white level. The old `DuplicateOutput` hands that back as BGRA8
clipped to 0..1, so SDR content comes out 3 times too bright in linear light. Run 5's numbers
fit exactly: the game's 40,120,200 is 0.021, 0.188, 0.578 in linear light; times 3.0 that is
0.064, 0.565, 1.73, which encodes as 71, 198 and 255 (clipped), what run 5 read.

The fix, in `windows/dxgi.rs`:

- Each time the duplication is made, read the output's colour space. On an advanced-colour
  output, duplicate with `IDXGIOutput5::DuplicateOutput1` offering only
  `DXGI_FORMAT_R16G16B16A16_FLOAT`. An SDR output offers BGRA8 first, as before.
- When duplication hands back FP16, read the monitor's SDR white level and convert each row
  with `maths::ScrgbToSrgb`: divide by the white level, encode sRGB, write BGRX8. It is one
  table entry per half-float bit pattern, so a pixel costs three lookups.
- Refuse rather than return wrong colours: an advanced-colour output where `DuplicateOutput1`
  fails, or where Windows reports no SDR white level, is an error, and `WindowsCapture` uses
  WGC there anyway.
- Keep the white level current: Windows' "SDR content brightness" slider changes it while
  the duplication goes on (it is not a mode change, so no `ACCESS_LOST` is expected). The
  level is read again once a second (`maths::WhiteLevelWatch`) and the table rebuilt only when
  it changed. Once a second because the slider is moved by hand and a reading is a
  display-configuration query, too much to do on every frame of a 60 Hz stream; the
  window-message route needs a window and a message loop the capture doesn't have. The first
  frames after a change can be off for up to a second. `DxgiStats::sdr_white_changes` counts
  the changes.

Proof:

- Unit tests (`maths.rs`, run on Linux and natively on the PC) encode sRGB colours as scRGB
  FP16 at white levels 1, 2.5, 3 and 6 and convert them back within 1 (the game's colour,
  its strip, white, black, the overlay's grip). Light above SDR white and negative values
  clip.
- A unit test moves the level from 3.0 to 5.0 during a capture: the old table gets the
  game's colour wrong, and the rebuilt one gives it back within 1; an unchanged or missing
  reading keeps the old table. The slider itself was not moved on the PC: it is a setting
  of a desktop people use, so the run on the PC shows the level read once and no change
  ("changes seen: SDR white 0" in run 15's `checks.txt`).
- Run 15, the primary monitor: the DXGI check "an HDR output is duplicated in FP16 and
  converted at its SDR white level" passes. The game's colour at the monitor's centre is
  40,120,200 exactly through DXGI, as through WGC. The overlay's grip reads 234,138,20 in both
  ([`03-overlay-none-dxgi.png`]({V}run15-primary-monitor/03-overlay-none-dxgi.png) against
  [`03-overlay-none-wgc.png`]({V}run15-primary-monitor/03-overlay-none-wgc.png); compare run
  5's too-bright one at [`run5-primary-monitor/03-overlay-none-dxgi.png`](../verification/phase3/capture/run5-primary-monitor/03-overlay-none-dxgi.png)).
- The half-transparent panel differs a little: DXGI reads 21,50,86 and WGC 24,54,92. An HDR
  desktop blends in linear light, and DXGI reads that blend. The check accepts either of the
  overlay's two blend models within 3: sRGB blending gives 24,54,92, linear-light blending
  23,52,87.

Cost: the conversion of a 3840x2160 frame takes 7.9 ms in a release build and 316 ms in a
debug build. That was measured on the Linux workstation with `taskset -c 0-3`, load average
94-103 (`cargo test --release -p iwr-capture --lib scrgb_4k -- --ignored --nocapture`).
The probe on the PC is a debug build, so its DXGI first frame on the 4K monitor took 481 ms in
run 15, of which 471 ms was reading the frame back and converting it.

## The first-frame clock check

The old check said: the first window frame was presented less than a second before the
probe got it. A frame's timestamp is when the compositor presented its content, on the QPC
clock. Bounding its age at delivery mixes two things: how old the content is, and how long
Windows took to deliver it. Neither is what the timestamp promises. In run 5 the content
was fresh but delivery was slow, and the check failed:

- The first frame was presented about 16 ms after `StartCapture` but delivered after 1066
  ms. Its age at delivery was 1051 ms (`frames[0].age_ms`).
- The "3.4 s" in run 5's log line was the *last* frame's age, an idle repeat that keeps its
  content's time.

The new check tests what the timestamp promises: it is on the QPC clock, and it is between the
start of the capture and the frame's arrival:

- WGC records `start_timestamp_ms` (`clock::monotonic_now()` at `StartCapture`).
- The probe records each frame's `arrival_ms` on the same clock.
- Both sources count frames whose time was not on that clock and was replaced by the arrival
  time (`clock_arrival`, which must be 0).

How long delivery takes is now reported, not bounded. WGC records the first `FrameArrived`
(`first_arrival_ms`), the first frame's present time (`first_present_ms`) and the slowest
read-back (`readback_ms_max`). Runs 15 and 16 delivered the first window frame 11 ms after
the start, 2 ms after Windows presented it. In run 11 (history, at 8340d045) the first
window frame was presented 14 ms after the start but only reached the frame pool at 1421 ms,
and its read-back took 4 ms. The session polls the pool every 50 ms for windows, as well as
waiting on the event, so the frame was not in the pool before then: the delay is Windows',
between composing the frame and handing it over, and not this code's.

## Run 5's slow move

Neither the geometry provider nor the PC's load: the check timed the first frame, not the
move. In run 5's `cap-follow.json`:

- `before` is null: no frame came in the probe's 800 ms warm-up.
- The move was made at 814.38 ms, and the first frame came at 1509.56 ms
  (`stats.first_frame_ms`).
- 1509.56 - 814.38 = 695.17 ms, the "move" time.

With no frame before the step, the first frame counted as the first one with new geometry.
The follow probe now waits up to 5 s for a first frame before the steps. It also logs how long
`SetWindowPos` itself took (`call_ms`), because that call waits for the game to handle its
messages. In runs 15 and 16 the moved geometry came 62 ms after the move (the call took 1.0
and 0.9 ms). The 50 ms poll stays: every other step was seen in 11 to 62 ms, except run 15's
restore at 564 ms (the restore check has no time bound; that run's restore had one frame).

## Runs 6 to 22

| Run | Commit | Fullscreen part on | Result |
|---|---|---|---|
| 6 | bd442c95 | second monitor (sRGB) | 31 of 31 |
| 7 | bd442c95 + `-Monitor` | primary (HDR) | 31 of 31 |
| 8 | 08a7977f | second, only | refused: a window that is not the test's stayed over it |
| 9 | 08a7977f | primary, only | 31 of 31 |
| 10 | 6dc0c244 | second, only | 26 of 31: the follow probe ended with an error (below) |
| 11 | 8340d045 | second, only | **31 of 31** |
| 12 | 8340d045 | primary, only | 31 of 31 |
| 13 | 6257b878 | second, only | 31 of 31 |
| 14 | 6257b878 | primary, only | refused (a window that is not the test's), and the follow to the other monitor failed (below) |
| 15 | 32ae978a | primary, only | **31 of 31** |
| 16 | 32ae978a | second, only | **31 of 31** |
| 17 | f84fdc17 | primary, only | 27 of 34: a window that is not the test's came up over the game during the overlay part (crops skipped, the game lost the foreground); the native tests passed first |
| 18 | f84fdc17 | primary, only | refused: the desktop was in use |
| 19 | f84fdc17 | primary, only | 31 of 31 |
| 20 | 1f558846 | primary, only | refused for the fullscreen part (a window that is not the test's covered the monitor); the native tests passed first (80 passed, 1 ignored) |
| 21 | 1f558846 | second, only | **31 of 31** |
| 22 | 1f558846 | primary, only | **31 of 31** |

Runs 21 and 22 ([`run21-secondary-monitor/`](../verification/phase3/capture/run21-secondary-monitor/),
[`run22-primary-monitor/`](../verification/phase3/capture/run22-primary-monitor/), native tests in
[`run22-primary-monitor/native-tests.log`](../verification/phase3/capture/run22-primary-monitor/native-tests.log), taken
in run 20) are the regression runs at 1f558846, where DXGI's normal and idle frames take
their geometry from `wgc::monitor_geometry` and a monitor change sends an idle frame at once.
Every DXGI check passes on both monitors: BGRA8 on the second, FP16 converted at SDR white
3.0 on the HDR primary, the monitor's logical rectangle and scale as geometry, and the game's
colour. `monitor_changes` is 0 in both, as nothing changed the display settings. All 16 PNGs
show only the test's windows.

Run 19 ([`run19-primary-monitor/`](../verification/phase3/capture/run19-primary-monitor/)) is at
f84fdc17: the monitor re-reads ("Monitor captures after a DPI or layout change") and the
re-read after `ACCESS_LOST`, on the HDR primary; `monitor_changes` is 0 in both monitor
captures, as nothing changed the display settings. Its eight PNGs show only the test's
windows. Runs 21 and 22 above supersede it on both monitors.

Runs 6 to 14 are history: what each found is below or above, and runs 15 and 16 repeat every
check at the current code.

Run 10 found a bug. After a minimise and restore, WGC handed out a frame in the minimised
window's 256x45 buffer after the pool had been remade for the restored size. The crop was
computed for the size the pool was last made for, so the read failed and the capture ended
("crop ... outside the 256x45 texture"). The fix is in "Frames in an older, smaller buffer".
Runs 6 and 9 also listed the overlay as still running 3 s after the run; it was
gone when looked at again. `run.sh` now looks for up to 30 s, and runs 11 to 16 left
nothing running.

## Frames in an older, smaller buffer

After `Recreate`, the WGC pool can still hand out a frame in a buffer of an older size, with
`ContentSize` already the new size: run 10's restored window in the minimised one's 256x45,
and, on a move to a monitor of another DPI, the resized window's 784x461 picture in a 779x459
buffer. Three attempts:

- 8340d045 bounded the crop by the texture, but sent the frame with geometry for the whole
  client area: about 248x14 pixels mapped over the whole window.
- 6257b878 dropped the frame and waited for one of the new size. Run 14 showed why that is not
  enough: the test game does not repaint after its DPI resize, so no frame of the new size
  came, and the idle repeat stretched the frame before it, from the other monitor, over the
  new place (scale 0.99 on a 1.0 monitor; the check failed).
- 32ae978a, now: a window frame gives the part its buffer holds, with that part's geometry
  (`maths::held_part`, `maths::part_geometry`); a part that is empty (run 10's: the client
  starts below the 45th row) gives no frame. An idle repeat at the same scale covers only
  its own pixels (`maths::idle_geometry`). A monitor frame that doesn't fit is dropped, as a
  monitor's size changes only with its mode, and then the whole desktop is drawn again.
  `WgcStats::stale_buffer` counts these frames (2 in runs 15 and 16), and the pool is remade at
  the new size as before.

In runs 15 and 16 the window on the second monitor gets 779x459 at scale 1.0 with
logical rectangle 3968,151 779x459: the part of the client those pixels show. Unit tests:
`a_cut_window_frame_gets_the_geometry_of_the_part_it_holds`,
`an_idle_frame_keeps_its_scale_on_the_same_monitor_and_stretches_across_dpi`,
`a_frame_in_a_smaller_older_buffer_is_not_used`.

## Threads and apartments

The pipeline may start a capture on one thread and poll it from another. WGC's `start` and
`next_frame` each put their thread in the multithreaded apartment once (`join_mta`, a
thread-local flag around `RoInitialize(RO_INIT_MULTITHREADED)`). Before, only the thread
that called `start` did, so a polling thread was in the implicit MTA only while some other
thread kept it alive. Everything the session keeps is agile: the capture item, the session,
the frame pool (`CreateFreeThreaded`) and its frames (the windows crate marks only agile
WinRT classes `Send`), and the WinRT Direct3D device over a D3D11 device made without
`SINGLETHREADED`. DXGI uses plain COM D3D11 and DXGI objects with no apartment rules. The
probe and the PC runs use one thread, so the cross-thread case is reasoned, not run.

The MTA itself is kept for the whole process: the first `join_mta` calls
`CoIncrementMTAUsage` and never gives the cookie back. The windows crate caches WinRT
activation factories process-wide (`GraphicsCaptureSession::IsSupported`,
`Direct3D11CaptureFramePool::CreateFreeThreaded`). When the last thread in the MTA ended,
as a pipeline restart ends the old capture thread, COM tore the apartment down and
unloaded those factories' DLLs, and the next capture thread's `IsSupported` read the
unloaded DLL: an access violation that ended `iwannaread run` on the PC when Local AI
restarted the pipeline (docs/phase3/app-windows.md "Bugs found and fixed"). The test
`the_capture_check_survives_the_threads_that_made_it` (`wgc.rs`) runs the check on three
threads in turn: on the PC it exited with 0xC0000005 before the change and passes with it.

## Monitor captures after a DPI or layout change

A scale change without a mode change (a 3840x2160 monitor from 175 % to 150 %) keeps the
frames 3840x2160 but moves the monitor's logical rectangle from 2194 to 2560 units wide, and
a layout change on another monitor can move this one's origin. Neither ends the capture.
So both backends read the monitor's place and scale again during a capture
(`maths::PlaceWatch`, `maths::take_reading`):

- once a second, as display settings change by hand and a reading enumerates the monitors;
- WGC also when a frame of another size comes, and DXGI right after `ACCESS_LOST` (a mode
  or resolution change, where the duplication is made again with the colour space and white
  level read again);
- when the place or scale changed, both backends send the last picture again at once with the
  new geometry, and every later repeat of an unchanged picture is placed where the monitor is
  now (`wgc::monitor_geometry`, which DXGI shares), so a desktop that doesn't redraw still
  gets it. `monitor_changes` in both backends' stats counts the changes.

Before f84fdc17 a WGC monitor capture kept the place and scale it read at start, and DXGI
re-read them only on its own one-second tick; until the commit after 9f81f5af, DXGI's repeats
of an unchanged picture kept the geometry the picture was captured with. Unit tests:
`a_monitors_place_is_read_again_each_second_and_on_a_new_frame_size`,
`a_scale_change_without_a_mode_change_gives_the_new_geometry`. Not run on the PC: it means
changing the display settings of a desktop people use.

## Known limit: a partial window frame and the read region

A window frame in an older, smaller buffer ("Frames in an older, smaller buffer") holds only
the top-left part of the window. The pipeline clips its read region to the frame
(`crates/pipeline/src/capture.rs`, the `clip(&geom.logical_to_frame(...), &frame.bounds())`
in `place`). When the region and the part don't overlap, for example a subtitle region at
the bottom of the window and a part cut above it, the region is empty and reading stops
(`observe` returns while `roi` is `None`) until a frame of the whole window arrives. A game
that doesn't repaint may not send one for a while. The capture crate can't fill the pixels it
was not given; the next frame in a buffer of the new size ends it. In runs 15 and 16 the part
was 779x459 of a 784x461 client, so a region would lose at most its last 2 to 5 pixels.
Not changed here: the fix would be in the pipeline (keep reading the last whole frame, or
read the part of the region that is held).

## Runs 15 and 16: both monitors (31 of 31 each)

Commit 32ae978a, the native unit tests first
([`run15-primary-monitor/native-tests.log`](../verification/phase3/capture/run15-primary-monitor/native-tests.log):
78 passed, 1 ignored, the conversion timing). Each run has its own `checks.txt`,
`summary.txt`, `driver.log`, `cap-*.json` and `follow.jsonl` in
[`run15-primary-monitor/`](../verification/phase3/capture/run15-primary-monitor/) and
[`run16-secondary-monitor/`](../verification/phase3/capture/run16-secondary-monitor/). The windowed part (window capture,
picker, follow across both monitors) runs on the primary monitor in both. Runs 11 and 12
([`run11-secondary-monitor/`](../verification/phase3/capture/run11-secondary-monitor/),
[`run12-primary-monitor/`](../verification/phase3/capture/run12-primary-monitor/)) are the same checks at 8340d045,
history now.

| Evidence | What it proves |
|---|---|
| `01-window-capture.png` ([16](../verification/phase3/capture/run16-secondary-monitor/01-window-capture.png), [15](../verification/phase3/capture/run15-primary-monitor/01-window-capture.png)) | WGC window capture: 936x536, the client area at scale 1.75, no title bar; centre 40,120,200, strip 10,20,40 at 5,5. The first frame's time lies between the start and its arrival on the QPC clock. |
| `02-monitor-wgc.png`, `02-monitor-dxgi.png` ([16](../verification/phase3/capture/run16-secondary-monitor/02-monitor-dxgi.png), [15](../verification/phase3/capture/run15-primary-monitor/02-monitor-dxgi.png)) | A 400x240 crop of the monitor capture, the game's colour through both APIs: 2560x1440 at scale 1.0 on the second monitor (BGRA8), 3840x2160 at 1.75 on the HDR primary (FP16, converted). |
| `03-overlay-none-*.png` ([16](../verification/phase3/capture/run16-secondary-monitor/03-overlay-none-dxgi.png), [15](../verification/phase3/capture/run15-primary-monitor/03-overlay-none-dxgi.png)) | Control: with capture affinity off, both APIs see the overlay's panel, text and grip. |
| `03-overlay-exclude-*.png` ([16](../verification/phase3/capture/run16-secondary-monitor/03-overlay-exclude-dxgi.png), [15](../verification/phase3/capture/run15-primary-monitor/03-overlay-exclude-dxgi.png)) | With `WDA_EXCLUDEFROMCAPTURE`, only the game: 40,120,200 exactly at the panel, grip, block and a transparent point, through WGC and DXGI on both monitors. |
| `04-window-under-overlay.png` ([16](../verification/phase3/capture/run16-secondary-monitor/04-window-under-overlay.png), [15](../verification/phase3/capture/run15-primary-monitor/04-window-under-overlay.png)) | A window capture of the fullscreen game under the overlay shows only the game. |

Every PNG was looked at: each shows only the test game, the S7 overlay, or a crop of them.

## Not checked

- Rotated monitors (DXGI's `Transform` comes from unit tests only). HDR games: an HDR monitor
  was tested with SDR content only (runs 7, 9, 12, 15); an HDR game's highlights above SDR white
  clip in DXGI's conversion, and what WGC's BGRA8 frames do with them was not looked at.
- Exclusive-fullscreen D3D9 or DX11 games. The test game is a GDI window, borderless when
  fullscreen.
- Windows 10. WGC needs build 1903 or later, and the borderless/cursor switches need 2004
  or later; on older builds `start` errors out for windows and falls back to DXGI for
  monitors.
- Window targets have no fallback when WGC is missing: there is no DXGI-crop path for a
  single window.
- The full app was not run for this report; `iwannaread run` on the same PC later passed 92 of 92 checks ([app-windows.md](app-windows.md)). This report covers `iwr-capture` and the pipeline's capture path.
- Why WGC delivered no frame in a buffer of the new size within 1.5 s after the move to the
  other monitor: whether the test game repainted after its DPI resize was not logged. The
  frame it did deliver is now described as the part it holds ("Frames in an older, smaller
  buffer").
- A change of the SDR white level during a capture on the PC (unit test only: "HDR monitors").
- A scale or layout change during a monitor capture on the PC, for WGC and for DXGI (unit
  tests only: "Monitor captures after a DPI or layout change").
- A WGC capture polled from a thread other than the one that started it ("Threads and
  apartments").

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
