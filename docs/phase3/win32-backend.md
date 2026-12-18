# Phase 3: the Win32 overlay backend

Status: **built and verified on a real Windows 11 desktop.** `iwannaread overlay` runs on the Win32 backend over a fullscreen test game: 68 of 68 checks passed in the evidence run (2026-12-18), and the nested Linux overlay e2e gives the same result on this branch as on `main`. `iwannaread run` (the pipeline) is still Linux-only.

## What is built

- `third_party/iced_layershell/src/win32/` is a `Backend::Win32` host inside iced_layershell, like the X11 one (ADR 0001). It is patch 0006 (`patches/exwlshelleventloop/0006-win32-backend-and-wayland-gated-to-linux.patch`), described in `third_party/layershellev/README.iwannaread.md` "The sixth patch".
  - `mod.rs`: the loop. It is a Win32 message pump (`MsgWaitForMultipleObjectsEx`) with iced_runtime's `UserInterface`, and it handles layer-shell actions, input windows, stacking, outputs and DPI.
  - `sys.rs`: window classes and procedures, monitors, the foreground hook, z-order queries and display affinity.
  - `gpu.rs`: wgpu on DX12 with a DirectComposition swap chain and premultiplied alpha.
- Both vendored crates build off Linux: their Wayland and X11 parts are gated to Linux.
- `iwr_surface::Win32` is implemented. Its `check` refuses only `keyboard: OnDemand` on an overlay surface. Its capture exclusion follows the Windows build (`crates/surface/src/win32_version.rs`).
- `iwannaread overlay` runs on the detected backend on every OS. On Windows that is Win32. On macOS it refuses with "the appkit surface backend is not built yet (Phase 4)" and exits with code 3. `run` stays Linux-only. The parts it uses still build everywhere, so `run` only has to be ungated later.
- `IWR_WIN32_SHOW_IN_CAPTURE=1` is a switch for evidence runs only: the backend then leaves its windows visible to screen captures (affinity `WDA_NONE`, logged as `affinity=Some(0)`), so a GDI capture shows what DWM composes. Without it every window is excluded from capture, and a capture shows only the game (section 10 below).

## The evidence run on Windows

`scripts/windows/overlay-e2e.sh` (Linux side) and `scripts/windows/overlay-e2e.ps1` (the desktop side) are adapted from the S7 driver (`spikes/s7-win32-iced/scripts/windows.{sh,ps1}`):

```sh
# under the PC's lock, after emptying the shared copy of the repo there
IWR_WIN_HOST=user@host nix develop -c scripts/windows/overlay-e2e.sh .cache/win32-e2e/<run>
# rerun the staged build (only the two scripts are copied again)
IWR_WIN_HOST=user@host W32E_SKIP_BUILD=1 nix develop -c scripts/windows/overlay-e2e.sh .cache/win32-e2e/<run>
```

1. It builds `-p iwannaread` and the S6 spike's test game and probe (`iwr-w32-game`, `iwr-w32-probe`) natively with MSVC on the PC (`scripts/windows/sync.sh run`, `-j 8`).
2. It stages them, ONNX Runtime's DLL, the bundled font (`NotoSansCJK-Regular.ttc`, the dev shell's `IWR_FONT_REGULAR`) and both scripts in `.cache\win32-e2e` on the PC, so a rebuild or another job emptying the shared copy never touches a running program.
3. `overlay-e2e.ps1` runs on the logged-in desktop through `spikes/win32-overlay/scripts/windows-session.ps1`. It refuses to start if the desktop was used in the last 60 s or if a window that is not the test's covers the test monitor, and every injected click goes through `iwr-w32-probe input`, which refuses to click anything but the test's own programs (`iwr-w32-*`, and `iwannaread` through `IWR_PROBE_OURS`).
4. The overlay runs as a user would start it: `iwannaread overlay --log … --output \\.\DISPLAYn`, with `IWR_FONT_REGULAR` set, `IWR_NO_SETUP=1` and `IWR_NO_HOTKEYS=1`. Everything is driven with `iwannaread ctl` over its named pipe; `ctl status` gives the rectangles (logical pixels; the driver converts them to physical pixels per monitor). Settings the run saves are removed afterwards if the run created them.
5. The Linux side fetches the results, keeps only the test's own windows in the logs (other titles become placeholders, and the run fails if one survives), replaces the account's home folder in paths with `USER`, converts the captures to PNG and adds the image checks.

The PC: Windows 11 Home build 26300, an RTX 4080 SUPER (the overlay renders on it: "Dx12 NVIDIA GeForce RTX 4080 SUPER, Bgra8UnormSrgb, premultiplied alpha, DxgiFromVisual") plus the CPU's integrated GPU. Two monitors: `\\.\DISPLAY1` 3840×2160 at 168 DPI (scale 1.75, primary) and `\\.\DISPLAY2` 2560×1440 at 96 DPI to its right.

## Results

Evidence: [`docs/verification/phase3/win32-backend/`](../verification/phase3/win32-backend/). [`checks.txt`](../verification/phase3/win32-backend/checks.txt) has every check (PASS, FAIL, INFO), [`hit-matrix.tsv`](../verification/phase3/win32-backend/hit-matrix.tsv) every injected click (who got it, and `WindowFromPoint` under the pointer), [`driver.log`](../verification/phase3/win32-backend/driver.log) the timeline, [`ctl.log`](../verification/phase3/win32-backend/ctl.log) every `ctl` call, [`overlay-visible.log`](../verification/phase3/win32-backend/overlay-visible.log) and [`overlay-excluded.log`](../verification/phase3/win32-backend/overlay-excluded.log) the backend's own log lines, [`status.jsonl`](../verification/phase3/win32-backend/status.jsonl) every `ctl status`, `game-*.jsonl` what each test game saw, and [`summary.txt`](../verification/phase3/win32-backend/summary.txt) the build and the sha256 of each staged program.

Section numbers are the driver's (`overlay-e2e.ps1`); each image is a GDI capture of the screen around the bar (only the test's windows show there: the driver checks that before every capture).

| What | Checks (checks.txt) | Images and data | What they prove |
|---|---|---|---|
| 1–2. Start | the overlay runs on `win32`; opens on the game's monitor; every monitor is an output; the surface covers its output; starts in Reading; the bundled CJK font loaded | [`00-game-only.png`](../verification/phase3/win32-backend/00-game-only.png), [`overlay-visible.log`](../verification/phase3/win32-backend/overlay-visible.log) ("win32 window opened": 3840×2160 on `\\.\DISPLAY1`, scale 1.75, topmost, DX12 with `DxgiFromVisual` and premultiplied alpha) | The game alone, before the overlay. The backend creates one topmost surface per monitor at the monitor's scale, on DX12 DirectComposition. |
| 3. The line in Japanese and English | the streamed line is the translation, complete; the input region is only the 24×24 grip; the game shows beside the panel exactly (40,120,200); the backplate is drawn | [`01-line-ja-en.png`](../verification/phase3/win32-backend/01-line-ja-en.png) | The speaker (葵), the English line and the original Japanese line under it (`setting show-original below`) are drawn in Noto Sans CJK: kanji and kana in one face, with the outline. Per-pixel alpha holds: the game shows unchanged around the rounded bar. |
| 4. In place | display `in_place`; two blocks at their rects, both fit; both blocks filled over the game | [`02-in-place-blocks.png`](../verification/phase3/win32-backend/02-in-place-blocks.png) | Translated blocks are drawn over an area of the game, one English and one Japanese, in the bundled font, filled so the original would be hidden. |
| 5. Click-through in Reading mode | a click on the panel body and on the transparent surface reaches the game; keys typed with the pointer over the panel reach the game; the window at the grip is the overlay's input window | [`hit-matrix.tsv`](../verification/phase3/win32-backend/hit-matrix.tsv), [`game-GAME.jsonl`](../verification/phase3/win32-backend/game-GAME.jsonl) | Real `SendInput` clicks: the game logs them, the overlay counts none; `WindowFromPoint` is the game everywhere except the grip, where it is `iwannaread-input`. |
| 6. Stays on top of a fullscreen game | from the overlay's start the game never lost foreground, activation or focus; the overlay is above the game in the z-order; still above after a click activates the game again; its input window too | [`03-over-the-game-after-a-click.png`](../verification/phase3/win32-backend/03-over-the-game-after-a-click.png) (z-order in checks.txt: `iwannaread-input > iwannaread-overlay > GAME`) | The topmost overlay stays above a borderless fullscreen game that has the foreground, also after a click on the game (a foreground change, after which the backend raises its windows and checks the z-order). |

| 7. Arrange and a drag | a click on the grip enters Arrange (not seen by the game); the input region covers the surface; a drag moves the panel by (+180, −120) logical px; the drag is not seen by the game; back in Reading the input region is the grip again | [`04-arrange.png`](../verification/phase3/win32-backend/04-arrange.png), [`05-arrange-dragged.png`](../verification/phase3/win32-backend/05-arrange-dragged.png) | The grip click, the toolbar and the corner handles; after a real press–move–release the bar sits 180 px right and 120 px up (status: 686,996 → 866,876), with the toolbar moved below it to stay on screen. |
| 8. Hide and show | `peek on` hides the bar (3 of 3); `peek off` brings it back with the same pixels (3 of 3); the text is unchanged; the game stayed the foreground window over 18 hides, shows and mode changes; the game never lost foreground, activation or focus; the overlay never got a key | [`06-hidden.png`](../verification/phase3/win32-backend/06-hidden.png) (one colour: the game), [`07-shown-again.png`](../verification/phase3/win32-backend/07-shown-again.png) | Hiding and showing keep the content and never move focus. The game's log has no `foreground`, `activate inactive`, `killfocus`, `ncactivate false` or `activateapp false` event from the overlay's start to section 9. |
| 9. 168 DPI to 96 DPI and back | the bar placed on `\\.\DISPLAY2` moves the overlay there; the surface is that monitor's logical size; the backend opened the window there at scale 1; the bar's physical height follows the scale (243 px at 168 DPI, 159 px at 96 DPI); the game shows beside it exactly; clicks there reach the game and the grip; that game kept the foreground; back on `\\.\DISPLAY1` the surface and the bar are as before | [`08-other-monitor.png`](../verification/phase3/win32-backend/08-other-monitor.png), [`09-back-on-first.png`](../verification/phase3/win32-backend/09-back-on-first.png) | The app hands the overlay to a new surface on the other monitor, and the backend lays it out at that monitor's DPI: the same bar is drawn at scale 1 there, and at 1.75 again after the move back. |
| 10. Capture exclusion (the product default) | every window reports affinity `WDA_EXCLUDEFROMCAPTURE` (17); a GDI capture (`BitBlt`, with and without `CAPTUREBLT`) shows only the game at the panel and the grip; the excluded overlay is still on screen (the window at the grip is its input window); after `ctl quit` the game is the foreground window; the game never lost focus | [`10-excluded.png`](../verification/phase3/win32-backend/10-excluded.png) (one colour: the game), [`overlay-excluded.log`](../verification/phase3/win32-backend/overlay-excluded.log) | Without the test switch the overlay is on screen but absent from screen captures, so OCR of a screen capture never reads it. |


## Failures on the way

The backend ran correctly on its first start on Windows: the first full run (54 of 64) failed only in the driver, never in the backend or the app. What failed, and the fix:

- **Status read before the surface existed.** `ctl` answers as soon as the app runs, before the backend has configured the surface, so the first status had no output and a 0×0 surface. The driver now waits for a configured surface.
- **`ctl game-rect` on the other monitor did not move the bar.** That is the app's rule, not a bug: after the user drags the bar (section 7), the bar stays where it was put (`auto_place` off). The driver now moves the bar with `ctl move` onto the other monitor, which hands the overlay to a new surface there, as dragging it there would.
- **The grip on the second monitor was clicked in the wrong place.** `ctl status` gives `input_region` in surface-local logical pixels (the surface covers its output), not global ones; on the first monitor, at origin 0, both agree. The driver adds the output's origin.
- **ANSI colours in the backend's log** broke the log checks: the overlay now runs with `NO_COLOR=1`, and the driver strips colours too.
- **The test game draws its own dialogue box**, so the game-only capture is not one colour; the check is now that the game's colour is the main one.
- **A second game activated after the overlay could not be set up on a desktop in use.** In one run the later game opened under the first (a program started from the session task may not take the foreground), so "the overlay is above the later game" proved nothing; that check was dropped from the evidence. Closing the first game to uncover the later one handed the monitor to another app's window that came forward, and the guard stopped the run before any click. Section 6 now checks the overlay over the game that has the foreground, before and after a click on it.
- **The desktop was in use.** The idle guard refused about a dozen attempts over an hour (another job's input reset the idle clock), and once a window that was not the test's covered the test monitor; the driver then started nothing. Retries were spaced five minutes apart, each under the PC's lock.

## Linux: the nested overlay e2e on this branch and on main

`scripts/e2e/overlay.sh` on sway and KWin (displays 151–154, runtime dirs under `/tmp/iwr-<uid>/`), once on this branch and once on `main` (ab3fb38a, a separate worktree and target), both built with `cargo build --workspace`:

| Compositor | This branch | main | Screenshots |
|---|---|---|---|
| sway | 56 passed, 0 failed | 56 passed, 0 failed | all 12 pixel-identical (`magick compare -metric AE -fuzz 2%`: 0) |
| KWin | 56 passed, 0 failed | 56 passed, 0 failed | all 12 pixel-identical (AE 0) |

The two runs on each branch ran in parallel; load averages (1, 5, 15 min) at the start were 55.15 87.41 77.42 for this branch and 42.16 78.62 75.00 for main, on a shared machine. Evidence: [`nested/`](../verification/phase3/win32-backend/nested/) (each run's `results.json`, its log with the load average, `compare.txt`, and the streamed-line screenshot from each compositor on this branch).

## Checked

| Check | Command | Result |
|---|---|---|
| Windows desktop e2e | `scripts/windows/overlay-e2e.sh` on the Windows test PC | 68 of 68 pass |
| Nested overlay e2e | `scripts/e2e/overlay.sh sway 151` and `kwin 152` on this branch; `153`, `154` on `main` | 56/56 each, same as `main` |
| Linux gates | `cargo fmt --check`, `clippy --workspace --all-targets -D warnings`, `cargo test --workspace`, `cargo deny check` | pass |
| Windows cross build | `nix develop .#windows -c cargo check --workspace --all-targets --target x86_64-pc-windows-gnu` | pass |
| Windows clippy | `clippy -p iwannaread -p iwr-surface --all-targets` and `-p iced_layershell --lib`, `--target x86_64-pc-windows-gnu -- -D warnings` | pass |
| macOS type check | `cargo check --target aarch64-apple-darwin -p iced_layershell -p iwr-surface` | pass |
| MSVC type check | `cargo check --target x86_64-pc-windows-msvc -p iwr-ui -p iwr-surface -p iced_layershell` | pass |
| Native Windows build | `scripts/windows/sync.sh run "build -j 8 -p iwannaread"` on the PC | pass |

## Not checked yet

- `iwannaread run` on Windows: capture, OCR and translation with the overlay (the capture source is another lane's; `run` is still gated to Linux).
- The settings sheet (a keyboard surface: activates on click, hands the foreground back on close) and the area picker on Windows: built, not driven by this run.
- The overlay over a fullscreen game started and activated after it (the backend re-raises its windows on every foreground change and checks the z-order after, the recipe S6 worked out). Not repeatable on the test PC while its desktop is in use (see "Failures on the way").
- A move between monitors by `WM_DPICHANGED` (a window dragged across): the app moves the overlay by opening a new surface on the other monitor, so this run checks that path; the backend's `WM_DPICHANGED` handling was proven in S6 and S7 only.
- `HideWindow` and `ShowWindow` in the backend: the app never sends them. Hide and show here are the app's own (`ctl peek on|off`), which keep the surface and redraw without the translations.
- Exclusive fullscreen, HDR, elevated games and anti-cheat (docs/surface-api.md "Not decided yet").
- The `iwannaread` binary cross-checked for macOS from Linux. OCR's C code (onig through iwr-vision) needs the macOS SDK, so this check runs on the Mac.
