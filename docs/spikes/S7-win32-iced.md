# S7 · iced in a DirectComposition Win32 overlay

Date: 2026-12-02. Evidence: [`docs/verification/phase3/s7-win32/`](../verification/phase3/s7-win32/), produced by the command in [Reproduce](#reproduce). Code: [`spikes/s7-win32-iced/`](../../spikes/s7-win32-iced/), its own Cargo workspace (throwaway, like S6). The PresentMon and WGC/DXGI checks are in [their own section](#presentmon-and-capture-exclusion), with evidence in [`presentmon/`](../verification/phase3/s7-win32/presentmon/).

S6 proved the Win32 window semantics with a GDI `UpdateLayeredWindow` prototype. S7 is the first step of the real Win32 backend: the product's renderer (iced_wgpu, with iced_runtime's `UserInterface`, no winit) drawing into a raw Win32 overlay through DirectComposition, run on a real Windows desktop through the S6 harness.

## Summary

**66/66 checks** in the committed run (56 from the driver, 10 image checks), at commit `7a54452a` (`summary.txt` has the program hashes). The run before it, from the same code uncommitted, also passed 66/66. The first run passed 60/62; its two failures and what changed are under [Earlier runs](#earlier-runs).

| Claim | Result | Evidence |
|---|---|---|
| iced renders into a DirectComposition visual with no fork patch | **Pass.** wgpu 28 (playtron-os/wgpu `1b9a82c3`, the product's pin) has `Dx12SwapchainKind::DxgiFromVisual`: wgpu-hal makes a DirectComposition device, target and visual for the HWND and a `CreateSwapChainForComposition` swap chain as its content. That surface offers `PreMultiplied` (an HWND swap chain offers only `Opaque`). iced_wgpu `Renderer::present` clears to transparent and draws the `UserInterface`. Backend `Dx12` on the discrete NVIDIA card, `Bgra8UnormSrgb`, `PreMultiplied`, `Fifo` | `checks.txt`, `overlay.jsonl` (`window_created`) |
| The window flags | **Pass.** `WS_POPUP` (style `0x94000000`) with `WS_EX_NOACTIVATE \| TOOLWINDOW \| TOPMOST \| NOREDIRECTIONBITMAP`, plus `LAYERED \| TRANSPARENT` for click-through. `SetLayeredWindowAttributes(255, LWA_ALPHA)` succeeds on the window that has no redirection bitmap, and the composition visual still shows. One surface per monitor, covering `rcMonitor`, Per-Monitor V2 | `checks.txt` |
| Per-pixel alpha, with capture exclusion off | **Pass, by pixel probes on DWM's composed picture** (GDI `BitBlt` from the screen DC) over the test game's solid (40,120,200). Where nothing is drawn the game shows exactly (40,120,200). The opaque grip is exactly (234,138,20). The panel (16,24,40 at alpha 180) reads (24,54,92), exactly the predicted premultiplied blend. The in-place block (250,246,235 at alpha 235) reads (244,246,243) against a predicted (244,247,242) | [01](../verification/phase3/s7-win32/01-reading.png), [02](../verification/phase3/s7-win32/02-block.png), `checks.txt` |
| Exclusion on: the overlay is absent from the capture | **Pass.** `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` reads back `0x11` on the DirectComposition window and on its input window. GDI capture, with and without `CAPTUREBLT`, shows only the game at the panel, the grip and the block. The whole capture is one colour, (40,120,200) | [03](../verification/phase3/s7-win32/03-excluded.png) |
| Reading mode is click-through except the grip | **Pass**, real `SendInput` clicks. The panel body, an empty area and the in-place block go to the game, and `WindowFromPoint` names the game there. The grip goes to the overlay's input window | `hit-matrix.tsv` |
| Clicks reach a real game of ours below | **Pass.** With the novel mini game (iced, winit, a DXGI flip swap chain) borderless fullscreen under the overlay, a Reading-mode click on the panel body reached the novel: its log has the click, the overlay's has none, and the novel stayed the foreground window | [08](../verification/phase3/s7-win32/08-over-novel.png), `novel.jsonl` |
| Arrange mode | **Pass.** The input window grows to the panel. It stays invisible: the panel pixel is unchanged, with no redirection bitmap and no content. Panel clicks go to the overlay; clicks outside it and on the block go to the game. A drag moved the panel 200 logical px, and iced redrew it 8 times as it moved | [04](../verification/phase3/s7-win32/04-arrange.png), [05](../verification/phase3/s7-win32/05-arrange-dragged.png) |
| Focus never moves across toggles and re-shows | **Pass.** After each of 19 `arrange`/`read`/`toggle`/`hide`/`show` commands (3 cycles, then a re-show in Arrange mode), the game was the foreground window. `hide` removed the overlay from the screen 3/3 and `show` brought it back 3/3. Afterwards the grip still took clicks and the body still passed them. Keys typed with the pointer over the panel reached the game. Over the whole run, the game's log has no loss of foreground, activation or focus, and the overlay counted `activate`, `setfocus` and `keydown` at 0 with 5 `MA_NOACTIVATE` answers | `checks.txt`, `game-GAME.jsonl`, `overlay.jsonl` |
| A move between the monitors (168 and 96 DPI) | **Pass.** `ctl monitor 0` moved the same HWND to `\\.\DISPLAY2`. Windows sent `WM_DPICHANGED` (96) from inside `SetWindowPos`; the overlay applied it once the call returned, resized the swap chain to 2560×1440 and laid iced out at scale 1 (panel 170 px high). Per-pixel alpha held there, and so did click-through and the grip. Moving back by device name sent `WM_DPICHANGED` (168): iced redrew at 3840×2160, and the capture after the round trip is byte-identical to the first one | [06](../verification/phase3/s7-win32/06-second-monitor.png), [07](../verification/phase3/s7-win32/07-back-on-first.png), `overlay.jsonl` (`monitor`, `dpichanged`) |
| PresentMon: no lost independent flip under the overlay | **Pass, on the 1440p monitor on the RTX at 143 Hz** (not the 4K: see [PresentMon and capture exclusion](#presentmon-and-capture-exclusion)). PresentMon 2.6.0 on the novel mini game (DX12 flip model, borderless fullscreen): every frame is `Hardware Composed: Independent Flip` alone, under the Reading-mode and Arrange-mode overlay, with it hidden and with display affinity off (3017 of 3017 frames). Frame pacing is unchanged and no frame was dropped. The overlay was static while recording | [`presentmon/`](../verification/phase3/s7-win32/presentmon/) `presentmon-summary.tsv`, `pm-*.csv` |
| `WDA_EXCLUDEFROMCAPTURE` against Windows.Graphics.Capture and DXGI desktop duplication | **Pass.** With exclusion on, a WGC capture of the monitor and a DXGI duplication frame both read the game's exact (40,120,200) at the panel, the grip and the block, as GDI does. With it off, all three read the panel blend (24,54,92) and the grip (234,138,20) exactly | [01](../verification/phase3/s7-win32/presentmon/01-wgc-not-excluded.png)–[04](../verification/phase3/s7-win32/presentmon/04-dxgi-excluded.png), `capture-*.json` |
| It builds natively on the PC | **Pass.** `scripts/windows/sync.sh` with MSVC and Rust 1.99, `-j 8`: no warnings in the spike. The Linux cross-check `clippy --target x86_64-pc-windows-gnu --all-targets -D warnings` is clean, and the 3 unit tests (geometry, blend model) pass | `summary.txt` |

## Findings that change the plan

1. **No iced or wgpu fork patch is needed for transparency on Win32.** The ROADMAP's "iced_wgpu `DxgiFromVisual` patch" now exists upstream in wgpu 28 as `Dx12BackendOptions::presentation_system = Dx12SwapchainKind::DxgiFromVisual`, already in the product's pinned fork. Select the DX12 backend and ask for `CompositeAlphaMode::PreMultiplied`. A backend that wants its own visual tree (for example, several visuals) passes `SurfaceTargetUnsafe::CompositionVisual` and commits the DirectComposition device itself.
2. **Click-through with DirectComposition still means `WS_EX_LAYERED | WS_EX_TRANSPARENT`.** With `WS_EX_NOREDIRECTIONBITMAP` and `SetLayeredWindowAttributes(255, LWA_ALPHA)`, the layered attribute costs nothing visible: only the visual's per-pixel alpha blends.
3. **A better input window than S6's.** A non-layered window with `WS_EX_NOREDIRECTIONBITMAP` and no content is invisible (DWM draws nothing for it) but hit-tested by its rectangle. S6's layered window at alpha 1/255 also left the pixel unchanged here, over this panel; over a bare game it tinted the capture by one level (S6). Use the no-redirection window.
4. **iced's colours blend in linear light** (the sRGB view, iced's default `GAMMA_CORRECTION`), and DWM composes the premultiplied result in sRGB space. A translucent panel comes out a little lighter than a naïve `c·a + bg·(1−a)`: (24,54,92) against (23,52,87) for the panel. That matches Linux, which uses the same renderer. Tests predict it with `ui::expected_over`.
5. **`WM_DPICHANGED` arrives re-entrantly** during the backend's own `SetWindowPos` when it moves the surface to another monitor. The backend must keep the DPI and apply it after the call, not drop it because its state is borrowed.
6. **The CJK text falls back across fonts.** On Windows, cosmic-text drew the kanji (今日, 天気) in a different face from the kana ([01](../verification/phase3/s7-win32/01-reading.png)). The Windows backend should load one CJK font explicitly, as Linux loads Noto Sans CJK (`IWR_FONT_REGULAR`), or bundle it.
7. **Costs.** GPU setup (instance, adapter, device, surface) took 1.7 s and the first frame 324 ms (pipelines, the system font scan). Later frames took 0.8–6.3 ms of CPU time to lay out, draw and submit at 3840×2160. That is CPU time only: GPU time and present latency were not measured. Hiding and showing the window kept the composition content, so no redraw is needed after a re-show.

## What ran

| Component | Version |
|---|---|
| Machine | A Windows PC (agent-notes/machines.md "Windows test machine"): Windows 11 Home 25H2, build 26200; discrete NVIDIA card (drives the 4K monitor; the overlay's adapter) and the AMD iGPU |
| Monitors | `\\.\DISPLAY1` 3840×2160 at 0,0, 168 DPI, primary (main suite); `\\.\DISPLAY2` 2560×1440 at 3840,0, 96 DPI |
| Overlay | `iwr-s7-overlay`: iced 0.15.0-dev (playtron-os/iced `00fd4d4`, the product's pin): iced_wgpu, iced_widget, iced_runtime. wgpu 28 DX12. `windows-sys` 0.61. Rust 1.99, MSVC |
| Test programs | `iwr-w32-game` (S6's solid-colour game that logs clicks, keys, activation and the foreground), `iwr-w32-probe` (z-order, `WindowFromPoint`, GDI pixels and captures, guarded `SendInput`), `iwr-novel` (the novel mini game, `tools/minigames`) |
| Session | The logged-in desktop through S6's `windows-session.ps1`, a one-shot interactive scheduled task. The suite would not start unless the desktop had been idle for 60 s. The whole session took 49 s (`driver.log`) |

The content is a fixed iwannaread-style scene (`src/ui.rs`): a subtitle panel with the source line, its translation and the grip, and an in-place translation block where a game's text box would be. It is not wired to capture or OCR. Every capture was taken only where `iwr-w32-probe covered` said the test's windows were all that showed. Every click went through the probe's guard, which refuses anything but the test's programs. The logs were redacted to the test's own windows before they left the run directory.

## Earlier runs

- **Run 1** (uncommitted code): 60/62.
  - "Arrange mode: the input window is invisible" failed. That run did not log the pixel it read, so the cause is unknown. Since then the check parks the pointer first, takes a capture (04) and logs the pixel. Runs 2 and 3 read (24,54,92), unchanged from Reading mode. S6's layered input window, measured for comparison right after, read the same.
  - The drag capture was aimed at the panel's old place, because the overlay logged no status after a drag. Now it logs one, and the capture covers the old and new places.
  - Its stray-process check ran while the overlay was still exiting. It now waits 3 s.
- **Run 2** (the code of `7a54452a`, uncommitted): 66/66.
- **Run 3** (`7a54452a`): 66/66, the evidence here.

## PresentMon and capture exclusion

Date: 2026-12-02, evening. Evidence: [`docs/verification/phase3/s7-win32/presentmon/`](../verification/phase3/s7-win32/presentmon/), from run 11 of `spikes/s7-win32-iced/scripts/presentmon.sh` (16/16 checks, `checks.txt`). The run used the code committed with this section; its harness is `scripts/presentmon.ps1`, and the capture probe is `src/bin/iwr-s7-capture.rs`.

**The setup changed since the morning's run.** The monitors had been re-cabled: the 4K monitor (`\\.\DISPLAY2` now, primary, 168 DPI) is on the AMD iGPU at 60 Hz, and the 1440p monitor (`\\.\DISPLAY1`, 2560×1440 at 3840,0, 96 DPI) is on the discrete NVIDIA card at 143 Hz. Windows had updated to build 26300. The 1440p monitor on the RTX was chosen, so **the measured setup is "1440p, RTX, 143 Hz", not the brief's 4K**. A window that is not the test's covered the whole 4K monitor (7800 of 7800 guard points). It was left alone and never read, and that run stopped before touching anything. Earlier, a small foreign window in the 4K's top-right corner stopped runs the same way.

**PresentMon.** Version 2.6.0, the console exe from the GameTechDev/PresentMon GitHub release `v2.6.0` (`PresentMon-2.6.0-x64.exe`, sha256 `b2a706bc6ad475749e3b7e3409263aa1e6906d45bdcf993f6dbc0f660188f1af`, the digest GitHub lists for the asset; the harness checks it on every run). It is not installed: the exe sits in `~/iwannaread-test/tools/presentmon` and nothing else was downloaded. It ran from the desktop task without elevation: the account is in Performance Log Users. It warned that processes started on another account would show as `<unknown>`, which did not affect ours. Each case was 10 s with `--process_name iwr-novel.exe --process_name iwr-s7-overlay.exe --v1_metrics --no_track_input`, so the CSVs hold only the test's processes (the harness drops any other row too).

**The game.** `iwr-novel --autoplay --fullscreen` on the 1440p monitor (the new `--position` flag puts it there) with `WGPU_BACKEND=dx12`: a DXGI flip-model swap chain, `SyncInterval` 1, presenting at its 60 Hz tick on a 143 Hz display. It was the foreground window throughout, and the guard found only the test's windows on the monitor before and after each recording.

| Case | Frames | PresentMode | Between presents, median (p95) | Display change: 2 / 3 refreshes | Until displayed, median | Dropped |
|---|---|---|---|---|---|---|
| Alone | 618 | Hardware Composed: Independent Flip ×618 | 16.60 ms (17.48) | 352 / 234 (32 at 1) | 6.09 ms | 0 |
| Overlay, Reading mode (excluded from capture, the default) | 600 | Hardware Composed: Independent Flip ×600 | 16.63 ms (17.44) | 359 / 240 | 4.91 ms | 0 |
| Overlay, Arrange mode (panel-sized input window) | 600 | Hardware Composed: Independent Flip ×600 | 16.63 ms (17.67) | 354 / 243 | 5.35 ms | 0 |
| Overlay hidden | 600 | Hardware Composed: Independent Flip ×600 | 16.62 ms (17.42) | 359 / 240 | 5.41 ms | 0 |
| Overlay, Reading mode, affinity none | 599 | Hardware Composed: Independent Flip ×599 | 16.62 ms (17.41) | 360 / 239 | 5.88 ms | 0 |

What it shows:
1. **The overlay costs the game nothing here.** The present mode is the same with and without it: no lost hardware flip and no added composition. Frame pacing is the same too: a 60 Hz game on a 143 Hz display alternates 2 and 3 refreshes (13.9 and 20.9 ms), in the same proportion in every case.
2. **The baseline is already an MPO plane.** Even alone, DWM gave the novel a hardware overlay plane (`Hardware Composed: Independent Flip`), not the primary plane (`Hardware: Independent Flip`). With the overlay on top, the game kept that plane, and DWM composed the overlay's DirectComposition visual on another plane. Why DWM chose a plane even for the lone game was not determined.
3. **Not measured:** an overlay that redraws while the game runs. The overlay rendered 3 times in the whole run (start, Arrange, re-show), and PresentMon logged no present of the overlay during the recordings. Also not measured: plain independent flip without MPO, the 4K monitor on the iGPU, exclusive fullscreen, and other GPUs. Where no overlay plane is free, any visible window over the game is expected to force `Composed: Flip`, whatever its size, because independent flip needs nothing else on the output. MPO planes are what avoid that. A surface sized to the panel rather than the whole monitor might need a smaller plane; that is untested.

**Capture exclusion beyond GDI.** The novel was closed, leaving the solid test game (40,120,200) under the overlay. `iwr-s7-capture` took a Windows.Graphics.Capture frame of the whole monitor (`CreateForMonitor`, free-threaded frame pool, cursor and border off, both accepted; first frame in 11 ms) and a DXGI desktop duplication frame (`DuplicateOutput` on the RTX's output; 12–15 ms). The frames stayed in memory: only four pixels and the crop around the panel left the process, and the guard had confirmed the crop shows only the test's windows.

| Affinity | Path | Transparent area | Panel (alpha 180) | Grip | Block (alpha 235) |
|---|---|---|---|---|---|
| none (reads 0) | GDI, WGC, DXGI | (40,120,200) | (24,54,92) | (234,138,20) | (244,246,243) |
| `WDA_EXCLUDEFROMCAPTURE` (reads 0x11) | GDI, WGC, DXGI | (40,120,200) | (40,120,200) | (40,120,200) | (40,120,200) |

All three paths agree exactly. In each state the WGC crop and the DXGI crop are byte-identical: [01](../verification/phase3/s7-win32/presentmon/01-wgc-not-excluded.png) and [03](../verification/phase3/s7-win32/presentmon/03-dxgi-not-excluded.png) show the panel, while [02](../verification/phase3/s7-win32/presentmon/02-wgc-excluded.png) and [04](../verification/phase3/s7-win32/presentmon/04-dxgi-excluded.png) are one colour, the game's. So `WDA_EXCLUDEFROMCAPTURE` keeps the overlay out of all three capture paths a screen translator or a recorder would use. A WGC capture of the game's own window was not tried: it never includes other windows, so it says nothing about exclusion.

## Not tested here

- An overlay that redraws while PresentMon records, plain independent flip without an MPO plane, and the 4K monitor on the iGPU ([PresentMon and capture exclusion](#presentmon-and-capture-exclusion)). Independent flip with the overlay on top was measured only on the 1440p monitor on the RTX.
- Topmost re-assertion against a later topmost game: S6 settled it for Win32, and S7 does not change the z-order handling.
- Exclusive fullscreen, HDR (the swap chain is 8-bit sRGB), the AMD iGPU as the overlay's adapter, and Windows 10.

## Reproduce

From the repo root on Linux, with the Windows PC logged in and idle:

```sh
IWR_WIN_HOST=user@windows-pc.local nix develop -c spikes/s7-win32-iced/scripts/windows.sh .cache/s7-windows/run3
```

It copies the tree to `~/iwannaread-test` and builds the S6 spike, this spike and `iwr-novel` there, one cargo at a time with `-j 8`. It stages the four programs in `~/iwannaread-test/.cache/s7-run/bin`, runs `scripts/windows.ps1` on the desktop through `spikes/win32-overlay/scripts/windows-session.ps1`, then fetches, redacts, converts the captures to PNG and adds the image checks. The evidence directory is that run's files, with `oxipng -o max --strip all` run on the captures. Linux checks:

```sh
nix develop .#windows -c cargo clippy --manifest-path spikes/s7-win32-iced/Cargo.toml --target x86_64-pc-windows-gnu --all-targets -- -D warnings
nix develop -c cargo test --manifest-path spikes/s7-win32-iced/Cargo.toml
```

PresentMon and the WGC/DXGI capture checks (the PC logged in and idle; `PMW_MONITOR` is the `EnumDisplayMonitors` index, 0 for the 1440p monitor in the committed run):

```sh
IWR_WIN_HOST=user@windows-pc.local PMW_MONITOR=0 nix develop -c spikes/s7-win32-iced/scripts/presentmon.sh .cache/s7-pm/run11
```

It fetches the pinned PresentMon exe into `~/iwannaread-test/tools/presentmon` once and checks its sha256 on every run. Then it builds and stages the five programs in `~/iwannaread-test/.cache/s7-pm/bin` and runs `scripts/presentmon.ps1` on the desktop. Last, it fetches the results, keeps only the test's processes and windows, and writes `presentmon-summary.tsv`. `PMW_FETCH_ONLY=1` processes the last run's results again.

## Rerun (2026-12-05, commit d2d9263f)

The suite was rerun on the final code (overlay layout `8e526e42`, compositor blur `a2fb9183` and later) on a Windows PC (Windows 11 build 26300, 19.2 GB free memory, the 4K monitor `\\.\DISPLAY1` primary at 168 DPI and the 1440p `\\.\DISPLAY2` at 3840,0). Evidence: [`windows-2026-12-05/`](../verification/phase3/s7-win32/windows-2026-12-05/), command as in [Reproduce](#reproduce) (`.cache/s7-windows/run4`).

- **55/55 checks pass, 0 fail** (all of them from `checks.txt`, image checks included), against 66/66 before. The missing checks (66 before, 55 now) are the second-monitor ones, as far as the log shows: the second test game timed out waiting to cover the 1440p monitor (`driver.log` 08:41:51, "a window that is not the test's covers monitor 0"), so nothing was clicked or captured there and no second-monitor capture was taken. They are NOT VERIFIED in this rerun, not passed.
- Everything else matches the earlier run: panel (24,54,92), grip (234,138,20), block (244,246,243), exclusion capture one colour, Arrange mode invisible input window, a drag of 200 logical px with 7 drag moves, a click through to the novel (log 0 to 1, overlay unchanged).
- All six captures were looked at: reading panel, block, the all-blue excluded capture, Arrange with its outline, the panel moved up after the drag (old place blank), and the panel over the novel. None blank or wrong.
- Nothing from the suite was left running on the PC.

## Second rerun (2026-12-05 evening, commit 758af7db)

Asked to redo the second-monitor (M1) checks now that the system picker dialog no longer covered the 1440p. **Not verified: the run stopped before any check.** Evidence: [`windows-2026-12-05-m1/`](../verification/phase3/s7-win32/windows-2026-12-05-m1/) (`foreign-cover.txt`, `s7-run-output.txt`, `run/driver.log`).

- Preflight: 24.4 GB free memory, SSH fine. The build of the three programs passed (37 GB free at the S7 start). Idle was 203 s, so the idle check passed without `-Force`.
- Monitors this run: monitor 0 `\\.\DISPLAY2` at 3840,0 (2560x1440, 96 DPI), monitor 1 `\\.\DISPLAY1` (3840x2160, 168 DPI, primary; the main-suite monitor).
- The driver timed out at "the game covers the test monitor" and stopped: **a window that is not the test's covers monitor 1 (the 4K)**, so nothing was clicked or captured (0 checks passed, 1 fatal). Read-only `iwr-w32-probe covered` on the 4K rectangle: 8160 of 8160 points foreign. The window above the test game is an app window, rectangle -12,-12,3864,2100 (maximised), no extended-style flags, below only the taskbar. The other windows were not touched; no captures exist, so none were looked at.
- Not done: the 1440p checks. Needs the 4K and 1440p left uncovered (or a yes for `-Force`, which does not remove a maximised window anyway).
- Workspace tests on the PC (`scripts/windows/sync.sh test --workspace`, [`workspace-test.log`](../verification/phase3/s7-win32/windows-2026-12-05-m1/workspace-test.log)): 713 passed, 16 failed, 11 ignored. All 16 failures are `iwr-local-ai` (`tests/hf.rs`, `manager.rs`, `server_lifecycle.rs`) with "`target\debug\examples/fake-llama is not built`": the helper in `crates/local-ai/tests/common/mod.rs` looks for `examples/fake-llama` with no `.exe`, so it does not find the Windows example (not investigated further, not fixed).
- Nothing left running on the PC; the scheduled task is deleted.

## Third attempt (2026-12-05 evening, commit 0fc5fb08)

After the app window on the 4K was minimised, `windows.sh` (no `-Force`) was run twice. Both times the driver refused before touching the desktop: "someone used this desktop 42 s ago" and, 90 s later, "8 s ago" (the desktop was in use). **Not verified:** 0 checks ran, no monitor was covered, no captures exist. The monitor list and the cover check were not reached, so the cabling is unread this time. Evidence: [`windows-2026-12-05-m1b/summary.txt`](../verification/phase3/s7-win32/windows-2026-12-05-m1b/summary.txt). `-Force` needs the maintainer's yes for the run. Nothing was left running on the PC.

## Fourth attempt (2026-12-05 evening, commit 5489b7c4, `-Force`)

With the maintainer's yes for this one run, `windows.sh` was run with `S7W_FORCE=1` (skips only the idle check), staged programs, 24 GB free. The idle check was skipped, and the driver stopped at the cover check again: "a window that is not the test's covers monitor 1" (the 4K, `\\.\DISPLAY1`, 3840x2160, 168 DPI, primary; monitor 0 is the 1440p `\\.\DISPLAY2` at 3840,0). **Not verified:** 0 checks ran, no clicks, no captures (none to look at), so there is no input to check in the game logs either. The windows that overlap the 4K, listed after the run, are in [`windows-2026-12-05-m1b/foreign-cover.txt`](../verification/phase3/s7-win32/windows-2026-12-05-m1b/foreign-cover.txt): besides the taskbar, a small always-on-top app window at 3287,433 (117x64, layered, tool window), an app window at 56,16 (3388x1958) and a maximised one at -12,-12 (3864x2100). The follow-up ran after the game had exited, so which one covered the game is not recorded. Nothing was moved or closed, nothing left running.

## Fifth attempt (2026-12-05 evening, commit 8282fd67, `-Force`): 66/66

With the maintainer's yes for this one run (`S7W_FORCE=1`, which skips only the idle check; the idle clock read 64.7 s anyway) and the windows moved off the 4K, the full suite ran including the second-monitor checks: **66 passed, 0 failed**, the same count as the first run. Evidence: [`windows-2026-12-05-m1c/`](../verification/phase3/s7-win32/windows-2026-12-05-m1c/) (`run/checks.txt`, `run/driver.log`, `run/shots/`). Staged programs reused, 32 GB free memory.

- Monitors read in this run: monitor 0 `\\.\DISPLAY2` at 3840,0 (2560x1440, 96 DPI, not primary), monitor 1 `\\.\DISPLAY1` (3840x2160, 168 DPI, primary; main suite). `covered` passed for both: "GAME-M1 covers the second monitor".
- Second monitor: after `ctl monitor 0` the overlay window is 3840,0 2560x1440, GetDpiForWindow 96, panel 4420,1154 1400x170, render scale 1 (WM_DPICHANGED applied); pixels there: transparent 40,120,200, panel background 24,54,92, grip 234,138,20, so per-pixel alpha holds. A click on the panel body (5120,1282) went to the game (WindowFromPoint = the second test game).
- Counters: overlay activate, setfocus and keydown stay 0 for the whole run; every game click and key logged the game as the foreground window.
- Input the test didn't send: none found. The game logs hold exactly the typed text `s7win` (5 key and char pairs, all with the game in the foreground) and clicks at the coordinates the driver sent; the novel log has the one guarded click. The foreground before the run was an app window (not ours), which the test never typed into.
- All eight captures were looked at: 01 reading panel (Japanese line over the English "Good morning. Lovely weather again today." on dark blue, orange square, blue background), 02 block (light grey block "The festival starts at six. Don't be late!"), 03 the exclusion capture (one flat blue, no overlay), 04 Arrange (the panel with an orange outline and "Arrange: drag to move"), 05 Arrange after the drag (the panel at the top, the area below it blank blue), 06 the second monitor (the same panel, 1480x250, on the 1440p), 07 back on the first monitor (the panel as in 01, no outline), 08 over the novel (the panel over the visual-novel game's Japanese line and its Auto/Skip/Log/Save/Load bar). None blank or wrong.
- Nothing left running on the PC. This replaces the NOT VERIFIED second-monitor result of the earlier attempts above.
