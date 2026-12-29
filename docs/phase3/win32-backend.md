(fixed in baa66a78: the last other-process window the foreground hook saw). That was still a guess: the hook also hears of windows that never really come to the front, and with the game on the second monitor (2026-12-28) one of them got the keyboard instead of the game. Now the backend notes the window in front when the click arrives. |# Phase 3: the Win32 overlay backend

Status: **built and verified on a real Windows 11 desktop.** `iwannaread overlay` runs on the Win32 backend over a fullscreen test game: 81 of 81 checks passed in the evidence run (2026-12-18, commit b80de0f6), including the settings sheet taking and returning the foreground and a z-order check that no longer misfires ("The z-order check" below). An earlier run (68 of 68, commit 8bbf8a67 with uncommitted changes) passed while that check logged a false cover every second. The nested Linux overlay e2e gives the same result on this branch as on `main`. `iwannaread run` on Windows came later and is in [app-windows.md](app-windows.md).

## What is built

- `third_party/iced_layershell/src/win32/` is a `Backend::Win32` host inside iced_layershell, like the X11 one (ADR 0001). It is patch 0006 (`patches/exwlshelleventloop/0006-win32-backend-and-wayland-gated-to-linux.patch`), described in `third_party/layershellev/README.iwannaread.md` "The sixth patch".
  - `mod.rs`: the loop. It is a Win32 message pump (`MsgWaitForMultipleObjectsEx`) with iced_runtime's `UserInterface`, and it handles layer-shell actions, input windows, stacking, outputs and DPI.
  - `sys.rs`: window classes and procedures, monitors, the foreground hook, z-order queries and display affinity.
  - `gpu.rs`: wgpu on DX12 with a DirectComposition swap chain and premultiplied alpha.
  - `cover.rs`: which windows count as covering an overlay in the z-order check, and the check's back-off (no Win32 calls; unit-tested in `crates/surface`). See "The z-order check" below.
- Both vendored crates build off Linux: their Wayland and X11 parts are gated to Linux.
- `iwr_surface::Win32` is implemented. Its `check` refuses only `keyboard: OnDemand` on an overlay surface. Its capture exclusion follows the Windows build (`crates/surface/src/win32_version.rs`).
- `iwannaread overlay` runs on the detected backend on every OS. On Windows that is Win32. On macOS it is the AppKit backend ([phase4/appkit-backend.md](../phase4/appkit-backend.md)). `run` was ungated on Windows afterwards ([app-windows.md](app-windows.md)); on macOS it still refuses (exit 3) until the app is wired there.
- `IWR_WIN32_SHOW_IN_CAPTURE=1` is a switch for evidence runs only: the backend then leaves its windows visible to screen captures (affinity `WDA_NONE`, logged as `affinity=Some(0)`), so a GDI capture shows what DWM composes, and `iwr_surface::Win32` reports the overlay as `NotExcluded`, so the OCR guard knows a screen capture holds it. Without it every window is excluded from capture, and a capture shows only the game (section 10 below).
- **When the overlay takes the foreground.** Overlay surfaces never do: they are never activated. A surface that takes keys is activatable, and the foreground moves to it in two cases only. The settings sheet (`OnDemand`) opens without activating and takes the foreground when it is clicked (section 8b). An `Exclusive` surface calls `SetForegroundWindow` when it opens, because it has to take keys without a click: the app asks for one only for the area picker over a capture card's mirror, where no game window wants the keys (`crates/app/src/overlay.rs`, `open_picker`). When such a surface closes, the backend hands the foreground back to the window it took it from: the one in front when the click arrived (`WM_MOUSEACTIVATE`, before the activation; `came_from`) or when it called `SetForegroundWindow`. It does so only if the surface is still the foreground window: if the person switched to another window meanwhile, the backend leaves the foreground alone (`remove_window` in `win32/mod.rs`).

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
| 6. Stays on top of a fullscreen game | from the overlay's start the game never lost foreground, activation or focus; the overlay is above the game in the z-order; still above after a click activates the game again; its input window too | [`03-over-the-game-after-a-click.png`](../verification/phase3/win32-backend/03-over-the-game-after-a-click.png) (z-order in checks.txt: three cloaked `ThumbnailDeviceHelperWnd` > `iwannaread-input` > `iwannaread-overlay` > `GAME`; no window of another program a person could see above the overlay) | The topmost overlay stays above a borderless fullscreen game that has the foreground, also after a click on the game (a foreground change, after which the backend raises its windows and checks the z-order). |
| 7. Arrange and a drag | a click on the grip enters Arrange (not seen by the game); the input region covers the surface; a drag moves the panel by (+180, −120) logical px; the drag is not seen by the game; back in Reading the input region is the grip again | [`04-arrange.png`](../verification/phase3/win32-backend/04-arrange.png), [`05-arrange-dragged.png`](../verification/phase3/win32-backend/05-arrange-dragged.png) | The grip click, the toolbar and the corner handles; after a real press–move–release the bar sits 180 px right and 120 px up (status: 686,996 → 866,876), with the toolbar moved below it to stay on screen. |
| 8. Hide and show | `peek on` hides the bar (3 of 3); `peek off` brings it back with the same pixels (3 of 3); the text is unchanged; the game stayed the foreground window over 18 hides, shows and mode changes; the game never lost foreground, activation or focus; the overlay never got a key | [`06-hidden.png`](../verification/phase3/win32-backend/06-hidden.png) (one colour: the game), [`07-shown-again.png`](../verification/phase3/win32-backend/07-shown-again.png) | Hiding and showing keep the content and never move focus. The game's log has no `foreground`, `activate inactive`, `killfocus`, `ncactivate false` or `activateapp false` event from the overlay's start to section 9. |
| 8b. The settings sheet takes and returns the foreground | `ctl settings` opens the sheet; opening it does not take the foreground; the game kept its focus while it opened; a click on it makes it the foreground window; keys typed then do not reach the game; Escape closes it; closing it hands the foreground back to the game; the overlay surface got no key | [`08b-settings-sheet.png`](../verification/phase3/win32-backend/08b-settings-sheet.png) (the sheet over the game, after the click), [`checks.txt`](../verification/phase3/win32-backend/checks.txt) (lines 51–60), [`overlay-visible.log`](../verification/phase3/win32-backend/overlay-visible.log) ("win32 activation … role=Sheet active=true", "win32 foreground handed back … ok=true"), [`game-GAME.jsonl`](../verification/phase3/win32-backend/game-GAME.jsonl) | The one keyboard surface behaves as the module docs say: it takes the foreground only when clicked, and on closing hands it back to the game. The first run at the fix's commit failed here: Windows gives `WM_ACTIVATE` no handle across processes, so the sheet never learned where the foreground came from (fixed in baa66a78: the last other-process window the foreground hook saw). |
| 9. 168 DPI to 96 DPI and back | the bar placed on `\\.\DISPLAY2` moves the overlay there; the surface is that monitor's logical size; the backend opened the window there at scale 1; the bar's physical height follows the scale (243 px at 168 DPI, 159 px at 96 DPI); the game shows beside it exactly; clicks there reach the game and the grip; that game kept the foreground; back on `\\.\DISPLAY1` the surface and the bar are as before | [`08-other-monitor.png`](../verification/phase3/win32-backend/08-other-monitor.png), [`09-back-on-first.png`](../verification/phase3/win32-backend/09-back-on-first.png) | The app hands the overlay to a new surface on the other monitor, and the backend lays it out at that monitor's DPI: the same bar is drawn at scale 1 there, and at 1.75 again after the move back. |
| 10. Capture exclusion (the product default) | every window reports affinity `WDA_EXCLUDEFROMCAPTURE` (17); a GDI capture (`BitBlt`, with and without `CAPTUREBLT`) shows only the game at the panel and the grip; the excluded overlay is still on screen (the window at the grip is its input window); after `ctl quit` the game is the foreground window; the game never lost focus | [`10-excluded.png`](../verification/phase3/win32-backend/10-excluded.png) (one colour: the game), [`overlay-excluded.log`](../verification/phase3/win32-backend/overlay-excluded.log) | Without the test switch the overlay is on screen but absent from screen captures, so OCR of a screen capture never reads it. |


## The z-order check

The backend re-raises its topmost windows when another program's window comes to the foreground, and a z-order query confirms the result shortly after and every second (`covered_by` in `win32/sys.rs`, `checks_due` in `win32/mod.rs`).

**What the first verified run (68 of 68) did not say.** In that run the query reported the overlay as covered about once a second for the whole run: [`before-fix/overlay-visible.log`](../verification/phase3/win32-backend/before-fix/overlay-visible.log) has 28 "win32 z-order check: covered, raising" lines and [`before-fix/overlay-excluded.log`](../verification/phase3/win32-backend/before-fix/overlay-excluded.log) 9, every one naming the same window, from the overlay's start to its quit. Raising never changed it. The checks passed because nothing a person could see was above the overlay; the log lines were wrong, and the report did not mention them.

**What the window was.** A read-only window query on the PC's desktop, with no overlay running ([`zorder-diagnosis.json`](../verification/phase3/win32-backend/zorder-diagnosis.json)), found it still there: class `ThumbnailDeviceHelperWnd`, owned by Explorer, 1×1 pixel at (0, 0) (the primary monitor's corner, so it overlaps an overlay there), extended style `WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOREDIRECTIONBITMAP | WS_EX_NOACTIVATE`, no constant alpha, and cloaked by DWM (`DWMWA_CLOAKED` = 1, `DWM_CLOAKED_APP`). Explorer keeps three of them. `IsWindowVisible` reports each one as visible, but DWM does not draw a cloaked window, so it never covers anything.

**The fix** (`win32/cover.rs`): a window above an overlay counts as covering it only if it is visible, not ours, not cloaked, not a layered window with constant alpha 0, not empty, and overlapping. Tool windows and shell windows are not skipped as such: a visible topmost tool window can cover the overlay. While the same window keeps covering an overlay after a raise, the check logs once (with the window's class, never its title), logs once more that it backs off, and doubles its gap up to 32 s; any other window, or none, resets it. A reset also drops a long check still waiting and brings the 1 s check back at once (`cover::schedule`): otherwise a foreground change that finds a new covering window would leave the next check up to 32 s away. The unit tests run the back-off on a fake clock. `cargo test -p iwr-surface` runs the rules' unit tests (`win32_cover::tests`, included from the vendored crate, whose own tests do not build outside its repository).

The driver now proves the overlay is on top rather than only above the game: its z-order lists every window above the overlay ("foreign <class>" for Windows' shell classes, "foreign app" for any other program's, with "(cloaked)" where it applies), a check fails if another program's window that a person could see overlaps the overlay above it, and two checks read the backend's log: no z-order line names `ThumbnailDeviceHelperWnd`, and at most two lines per covering window. In the evidence run (81 of 81) the backend logged no z-order line at all, in either overlay run; the list above the overlay was the three cloaked helpers and the test's own windows.

## The colours

**What was wrong.** Until this fix every dark colour of the overlay and of Settings came out washed out on Windows. iced is built with its default `web-colors`, so its pipelines write colours that are already sRGB-encoded. The backend chose an sRGB surface format, which encodes them a second time. `gpu.rs` now chooses the format the way iced_wgpu's own compositor does (`surface_formats`): a plain 8-bit format while `GAMMA_CORRECTION` is off, an sRGB one if it is ever on. A unit test holds both cases.

**The check.** `overlay-e2e.ps1` reads the pixels of the bar at opacity 1 and of the Settings background from the screen and compares them with the Midnight theme's own colours, within 6 a channel; `overlay-e2e.sh` then counts how much of the two captures has that colour.

| Read from the screen | Midnight's own colour | Before | After |
|---|---|---|---|
| The bar at opacity 1 | 8,10,15 | 48,56,69 | 8,10,15 |
| Settings, between its cards | 15,17,23 | 69,73,85 | 15,17,23 |

Both runs are of 2026-12-28 on the 96 DPI second monitor of the PC, minutes apart, with the same code except `gpu.rs`: [`before-second-screen/`](../verification/phase3/win32-colours/before-second-screen/) (70 passed, 5 failed: the five colour checks, nothing else) and [`after-second-screen/`](../verification/phase3/win32-colours/after-second-screen/) (75 of 75). The part of the test on the other monitor was off, so as not to cover it.

| | Before | After |
|---|---|---|
| The bar at opacity 1 | ![](../verification/phase3/win32-colours/before-second-screen/01b-subtitle-opaque.png) | ![](../verification/phase3/win32-colours/after-second-screen/01b-subtitle-opaque.png) |
| Arrange mode | ![](../verification/phase3/win32-colours/before-second-screen/04-arrange.png) | ![](../verification/phase3/win32-colours/after-second-screen/04-arrange.png) |
| Settings | ![](../verification/phase3/win32-colours/before-second-screen/08b-settings-sheet.png) | ![](../verification/phase3/win32-colours/after-second-screen/08b-settings-sheet.png) |

The same colours came out on the 168 DPI primary monitor a week earlier, before the fix: [`before/`](../verification/phase3/win32-colours/before/).

Pictures taken before this fix show the old colours: `win32-backend/`, `s7-win32/`, `capture/` and `app-windows/shots/` under `docs/verification/`, and the `Bgra8UnormSrgb` in their logs. What S7 (item 4) and [`capture.md`](capture.md) say about blending in linear light was measured with that sRGB format.

## Failures on the way

The backend ran correctly on its first start on Windows: the first full run (54 of 64) failed only in the driver, never in the backend or the app. What failed, and the fix:

- **Status read before the surface existed.** `ctl` answers as soon as the app runs, before the backend has configured the surface, so the first status had no output and a 0×0 surface. The driver now waits for a configured surface.
- **`ctl game-rect` on the other monitor did not move the bar.** That is the app's rule, not a bug: after the user drags the bar (section 7), the bar stays where it was put (`auto_place` off). The driver now moves the bar with `ctl move` onto the other monitor, which hands the overlay to a new surface there, as dragging it there would.
- **The grip on the second monitor was clicked in the wrong place.** `ctl status` gives `input_region` in surface-local logical pixels (the surface covers its output), not global ones; on the first monitor, at origin 0, both agree. The driver adds the output's origin.
- **`--output` opened on the primary monitor for a few seconds** (2026-12-28, a busy start with the game on the second monitor; a bug in the app). The app waits 1.5 s for the list of monitors, then lets the backend choose where the overlay opens. The surface has no monitor's name then, and the bar was placed as if its monitor were at 0,0, so the overlay followed the bar to the primary monitor until something placed the bar again. A surface without a name now goes to the monitor `--output` names once the list is there (`hand_off_target` in `crates/app/src/overlay.rs`, with a unit test).
- **ANSI colours in the backend's log** broke the log checks: the overlay now runs with `NO_COLOR=1`, and the driver strips colours too.
- **The test game draws its own dialogue box**, so the game-only capture is not one colour; the check is now that the game's colour is the main one.
- **A second game activated after the overlay could not be set up on a desktop in use.** In one run the later game opened under the first (a program started from the session task may not take the foreground), so "the overlay is above the later game" proved nothing; that check was dropped from the evidence. Closing the first game to uncover the later one handed the monitor to another app's window that came forward, and the guard stopped the run before any click. Section 6 now checks the overlay over the game that has the foreground, before and after a click on it. **The check of a later fullscreen game was dropped, and nothing in the evidence shows the overlay above a game activated after it.** The message of commit 8bbf8a67 (the driver) still lists "staying on top of a later fullscreen game" among the checks; that is wrong, and the commit is kept as it is because rewriting it would need a force-push.
- **The desktop was in use.** The idle guard refused about a dozen attempts over an hour (another job's input reset the idle clock), and once a window that was not the test's covered the test monitor; the driver then started nothing. Retries were spaced five minutes apart, each under the PC's lock.

## Linux: the nested overlay e2e on this branch and on main

`scripts/e2e/overlay.sh` on sway and KWin (displays 151–154, runtime dirs under `/tmp/iwr-<uid>/`), once on this branch and once on `main` (ab3fb38a, a separate worktree and target), both built with `cargo build --workspace`:

| Compositor | This branch | main | Screenshots |
|---|---|---|---|
| sway | 56 passed, 0 failed | 56 passed, 0 failed | all 12 pixel-identical (`magick compare -metric AE -fuzz 2%`: 0) |
| KWin | 56 passed, 0 failed | 56 passed, 0 failed | all 12 pixel-identical (AE 0) |

The two runs on each branch ran in parallel; load averages (1, 5, 15 min) at the start were 55.15 87.41 77.42 for this branch and 42.16 78.62 75.00 for main, on a shared machine. Evidence: [`nested/`](../verification/phase3/win32-backend/nested/) (each run's `results.json`, its log with the load average, `compare.txt`, and the streamed-line screenshot from each compositor on this branch).

After the z-order fixes (run at commit b80de0f6; 688a2364 also changed `iwr_surface::Win32`'s capture exclusion), the branch ran again on sway alone (display 156; load average 41.71 66.17 70.23 at the start): 56 passed, 0 failed, and all 12 screenshots pixel-identical to the branch's earlier sway run (AE 0). Evidence: `nested/after-zorder-fix-sway.log`, `nested/after-zorder-fix-sway-results.json`, `nested/after-zorder-fix-compare.txt`.

## Checked

| Check | Command | Result |
|---|---|---|
| Windows desktop e2e | `scripts/windows/overlay-e2e.sh` on the Windows test PC | 81 of 81 pass at b80de0f6 (79 of 79 at baa66a78) (68 of 68 earlier, before the z-order fix and the sheet section) |
| Z-order rules and the capture switch | `cargo test -p iwr-surface` (`win32_cover::tests`, `the_win32_evidence_switch_puts_the_overlay_in_captures`) and `cargo test -p iwannaread` | pass (59 and 77+2) |
| Nested overlay e2e after the fix | `scripts/e2e/overlay.sh sway 156` at b80de0f6 | 56/56, screenshots identical |
| Nested overlay e2e | `scripts/e2e/overlay.sh sway 151` and `kwin 152` on this branch; `153`, `154` on `main` | 56/56 each, same as `main` |
| Linux gates | `cargo fmt --check`, `clippy --workspace --all-targets -D warnings`, `cargo test --workspace`, `cargo deny check` | pass |
| Windows cross build | `nix develop .#windows -c cargo check --workspace --all-targets --target x86_64-pc-windows-gnu` | pass |
| Windows clippy | `clippy -p iwannaread -p iwr-surface --all-targets`, `-p iced_layershell --lib` and `--manifest-path spikes/win32-overlay/Cargo.toml --all-targets`, `--target x86_64-pc-windows-gnu -- -D warnings` | pass |
| macOS type check | `cargo check --target aarch64-apple-darwin -p iced_layershell -p iwr-surface` | pass |
| MSVC type check | `cargo check --target x86_64-pc-windows-msvc -p iwr-ui -p iwr-surface -p iced_layershell` | pass |
| Native Windows build | `scripts/windows/sync.sh run "build -j 8 -p iwannaread"` on the PC | pass |

## Not checked yet

- `iwannaread run` on Windows was not run for this report; it was later, on the same PC: 92 of 92 checks ([app-windows.md](app-windows.md)). The area picker over a window capture passed there (`ctl select`).
- The area picker on Windows, and with it the one `SetForegroundWindow` call on opening (an `Exclusive` surface). The app opens an `Exclusive` picker only over a capture card's mirror, and capture cards on Windows are another lane's work, so the harness cannot reach that path yet. Whether Windows grants that call (its foreground lock) is not measured.
- Closing a keyboard surface after the person switched to another window: the backend then hands nothing back (`remove_window` checks that the surface is still the foreground window first). That is read from the code; no run switched windows while the sheet was open.
- The hand-back skipping a hidden, cloaked or minimised window (it then takes the next window the foreground hook saw: `cover::hand_back_to`, `sys::can_take_foreground`): unit-tested only.
- A window that keeps covering the overlay on Windows, so the back-off and its reset run on the desktop: unit-tested on a fake clock only. The driver has no test window that re-raises itself over a topmost one, and no other window on the test desktop covers the overlay.
- The overlay over a fullscreen game started and activated after it: the check was dropped (see "Failures on the way"), so nothing shows it (the backend re-raises its windows on every foreground change and checks the z-order after, the recipe S6 worked out). Not repeatable on the test PC while its desktop is in use (see "Failures on the way").
- A move between monitors by `WM_DPICHANGED` (a window dragged across): the app moves the overlay by opening a new surface on the other monitor, so this run checks that path; the backend's `WM_DPICHANGED` handling was proven in S6 and S7 only.
- `HideWindow` and `ShowWindow` in the backend: the app never sends them. Hide and show here are the app's own (`ctl peek on|off`), which keep the surface and redraw without the translations.
- Exclusive fullscreen, HDR, elevated games and anti-cheat (docs/surface-api.md "Not decided yet").
- The `iwannaread` binary cross-checked for macOS from Linux. OCR's C code (onig through iwr-vision) needs the macOS SDK, so this check runs on the Mac.
