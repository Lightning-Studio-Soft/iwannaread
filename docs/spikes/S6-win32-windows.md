# S6 · Win32 overlay prototype on real Windows

Date: 2026-12-01. Evidence: [`docs/verification/phase1/s6-win32-windows/`](../verification/phase1/s6-win32-windows/), produced by the commands in [Reproduce](#reproduce). Code: [`spikes/win32-overlay/`](../../spikes/win32-overlay/) (throwaway), the same three programs as [the Wine run](S6-win32.md), plus real input injection in the probe and a Windows driver.

The Wine run left six questions that "only a Windows machine can prove": DWM, display affinity, `WS_EX_NOACTIVATE` on its own, the low-level-hook race, mixed DPI, and exclusive fullscreen. This run answers the first five on a Windows PC. Exclusive fullscreen, and the capture APIs other than GDI, are still open.

## Summary

| Claim | Under Wine 11 | On Windows 11 25H2 | Evidence |
|---|---|---|---|
| The draft overlay surface maps onto Win32 (one `WS_POPUP` per monitor, `LAYERED \| TRANSPARENT \| TOPMOST \| NOACTIVATE \| TOOLWINDOW`, Per-Monitor V2) | Pass | **Pass**, on a 3840×2160 monitor at 168 DPI (175%) | `checks.txt` |
| Per-pixel alpha through `UpdateLayeredWindow(ULW_ALPHA)` | Pass with xcompmgr; 1-bit without | **Pass under DWM**: the game shows exactly (40,120,200) through alpha 0; the panel is the exact alpha-180 blend (20,43,73); the grip 233,137,20 (expected 234,138,20) | [01](../verification/phase1/s6-win32-windows/01-reading.png) |
| Topmost over a borderless monitor-sized game, re-asserted over a topmost game | Pass in the Win32 z-order; the X stacking did not follow the re-raise | **Pass, and the screen follows** (DWM composes the Win32 z-order): the panel blends over the red topmost game (67,26,26) after the re-raise. The foreground event alone loses the race here too; the event plus the 250 ms z-order check restores it | [04](../verification/phase1/s6-win32-windows/04-reasserted-over-topmost-game.png), `windows-*.json` |
| Reading mode is click-through except at the grip | `split` 7/7; `poll` and `llhook` 6/7 (a click right after a jump onto the grip goes to the game) | `split` **7/7**; **`llhook` 7/7: no race on Windows**; `poll` 6/7 (the race stays: 3/3 to the game in one run, 2 of 3 in the next); `alpha` 5/7; `nchittest` 5/7 (`HTTRANSPARENT` over another process's window: the click reaches nobody, as under Wine) | `hit-matrix.tsv` |
| Focus never moves | Pass, with `MA_NOACTIVATE` | **Pass**: no activation, focus or key reached the overlay in all the clicks (7 through the grip's input window) and 5 drags; every game click and key logged the game as foreground; keys typed right after clicking the overlay, and with the pointer over it, reached the game | `game-GAME.jsonl`, `overlay.jsonl` |
| `WS_EX_NOACTIVATE` alone (`DefWindowProc` answers `WM_MOUSEACTIVATE`) | One click made the overlay the foreground window | **The game stays the foreground window, but the clicked input window is still activated inside its own thread** (`WM_NCACTIVATE`, `WM_ACTIVATE` with `WA_CLICKACTIVE`, `WM_SETFOCUS`). Keep answering `MA_NOACTIVATE` | `fg-defwindowproc.json`, `overlay.jsonl` |
| Arrange mode takes the click and drags | Pass | **Pass** with every strategy: the panel moved 200 logical px (350 physical) | [03](../verification/phase1/s6-win32-windows/03-arrange-dragged.png), `drag-*.json` |
| Multi-monitor and **mixed DPI** | Two monitors at one DPI; `WM_DPICHANGED` never sent | **Pass**: `ctl monitor 0` moved the same HWND from the 168-DPI monitor to the 96-DPI one, `WM_DPICHANGED` arrived with 96, the panel was laid out again (298 → 170 px high), clicks passed through on that monitor; back by device name (`\\.\DISPLAY1`) at 168 DPI | [05](../verification/phase1/s6-win32-windows/05-second-monitor.png), `overlay.jsonl` |
| `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` | A stub (`FALSE`, error 8) | **Works**: reads back `0x11`, and a GDI capture (`BitBlt`, with and without `CAPTUREBLT`) shows only the game where the overlay is. **The `split` input windows need the affinity too**: without it the grip's input window showed in the capture at alpha 1/255 (40,120,199 for 40,120,200). The prototype now applies it to them | [02](../verification/phase1/s6-win32-windows/02-excluded.png), `checks.txt` |
| `WDA_MONITOR` (what exclusion falls back to before Windows 10 2004) | — | Reads back 1; for this layered window **the capture shows no black box**: the overlay is absent, as with exclusion | `checks.txt` |

Totals: **74/74 checks** in the committed run (68 from the driver, 6 image checks), at commit `3397a37` plus this review's working tree (`summary.txt` has the program hashes). Earlier runs on the way:
- the first found the three things the checks then had wrong or the prototype lacked (input windows without the affinity; `WDA_MONITOR` expected black; the `DefWindowProc` result);
- the second passed everything but a capture check that expected the excluded capture to show more than the game;
- a third stopped itself: the test game opened under two windows of other apps (it could not take the foreground), the guard refused every click onto them, and the captures it took showed the desktop, so they were deleted without being opened. Since then the game raises itself without activating, and nothing is clicked or captured until the test's windows cover the monitor.

## What ran

| Component | Version |
|---|---|
| Machine | A Windows PC (agent-notes/machines.md "Windows test machine"): Windows 11 Home 25H2, build 26200; 16-core Ryzen; NVIDIA discrete NVIDIA card (the 4K monitor) and the AMD iGPU (the 1440p one) |
| Monitors | `\\.\DISPLAY1` 3840×2160 at 0,0, 168 DPI, primary (the main suite); `\\.\DISPLAY2` 2560×1440 at 3840,0, 96 DPI |
| Prototype | Rust 1.99.1, MSVC (Visual Studio 2026), `windows-sys` 0.61.2, built on the PC; hashes in `summary.txt` |
| Session | The logged-in user's desktop (session 1), reached through a one-shot interactive scheduled task (`windows-session.ps1`), because programs started over SSH have no desktop |
| Input | Real `SendInput` from `iwr-w32-probe input`: absolute moves over the virtual desktop (so the low-level hook sees them), clicks, drags, Unicode keys. Every click is refused unless the window under the pointer belongs to `iwr-w32-*.exe`, and typing unless the foreground window does |
| Pixels | GDI captures (`BitBlt` from the screen DC), which on Windows read DWM's composed picture: the same as on screen, except for windows excluded from capture |

The suite did not start unless the desktop had been idle for a minute. The test's windows covered both monitors for about two minutes. Logs name only the test's own windows: the wrapper replaces every other window in the JSON (the probe's z-order lists every visible window on the desktop) before anything is kept.

## Findings that change the plan

1. **Input windows inherit the overlay's capture exclusion.** An auxiliary input surface is a top-level window of its own; at alpha 1/255 it is invisible, but captures still contain it. For OCR that is harmless; for the claim "the overlay is excluded" it is not. Surface API change 5 should say that auxiliary surfaces take every capture-visible property of the visual surface, `exclude_from_capture` first.
2. **A `WH_MOUSE_LL` toggle is race-free on Windows** (3/3 jump clicks reached the grip, in both runs), as the Wine report guessed: the hook runs before the click is routed, where Wine routes through X first. `split` stays the choice (no hook, which Windows removes when it times out and anti-cheat software watches, and no toggling), but `llhook` is a sound `Emulated` fallback on Win32. The pointer poll is not.
3. **`MA_NOACTIVATE` stays required.** `WS_EX_NOACTIVATE` alone keeps the foreground where it was, but the clicked window still becomes its thread's active, focused window. Surface API change 6 keeps all three (`WS_EX_NOACTIVATE`, `MA_NOACTIVATE`, `SW_SHOWNOACTIVATE`).
4. **Re-asserting topmost needs the event plus the z-order check on Windows too**: the event alone left the overlay under the topmost game 1.5 s later.
5. **`CaptureExclusion::BlackedOut` did not occur for the layered overlay**: `WDA_MONITOR` hid it from the capture like `WDA_EXCLUDEFROMCAPTURE`. Whether Windows 10 before 2004 behaves the same is untested.
6. **Mixed DPI works as the API draft assumes**: the same window moves, Windows sends `WM_DPICHANGED`, and the backend lays out again in logical units. The suggested rectangle Windows passes (1463×823 for a 2560×1440 monitor) is meant for normal windows; the overlay keeps covering its monitor and ignores it.

## Not tested here

- Windows.Graphics.Capture and DXGI desktop duplication against `WDA_EXCLUDEFROMCAPTURE` (only GDI was measured).
- Exclusive fullscreen, flip-model games, independent flip and MPO (PresentMon): S7.
- Games running elevated (UIPI), anti-cheat, HDR, ARM64, Windows 10.
- The real Win32 backend (S7): DirectComposition, the iced renderer, the app's own overlay. `iwannaread.exe` on Windows still only probes (`"backend": "win32", "implemented": false`); `overlay` and `run` say they are not implemented there yet, and `ctl` has no transport (the control socket is a Unix socket).

## Reproduce

From the repo root on Linux, with the Windows PC logged in and idle:

```sh
IWR_WIN_HOST=user@windows-pc.local nix develop -c spikes/win32-overlay/scripts/windows.sh .cache/s6-windows/run3
```

It copies the spike to `~/iwannaread-s6` on the PC, builds it there (`windows-build.ps1`), runs `windows.ps1` on the desktop through `windows-session.ps1`, then fetches the logs and captures into `.cache/s6-windows/run3/run`, redacts other windows' names, converts the captures to PNG and adds the image checks. The evidence directory is that folder with the captures renamed `NN-*.png` and `oxipng -o max --strip all` run on them.
