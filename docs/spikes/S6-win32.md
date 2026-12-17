# S6 · Win32 overlay prototype under Wine (the Win32 half)

Date: 2026-10-09. Evidence: [`docs/verification/phase1/s6-win32/`](../verification/phase1/s6-win32/), produced at commit `afae231` by the commands in [Reproduce](#reproduce). Code: [`spikes/win32-overlay/`](../../spikes/win32-overlay/) (throwaway).

ROADMAP item (Phase 1, "Surface API checkpoint"): "**S6 ·** Throwaway Win32 and AppKit overlay prototypes on real Windows and macOS machines, against the draft surface API. Fold what they teach back into the API before X11 builds on it." There is no Windows machine, so the Win32 half ran under **Wine 11**. This report covers that half only; the AppKit half is a separate report.

## Summary

| Claim | Result under Wine 11 | Evidence |
|---|---|---|
| **The draft overlay surface maps onto Win32**: one `WS_POPUP` per monitor, `WS_EX_LAYERED \| TRANSPARENT \| TOPMOST \| NOACTIVATE \| TOOLWINDOW`, panel drawn inside | **Pass.** Styles, window rect = the monitor's rect, Per-Monitor V2 | `xvfb-summary.txt`, `xvfb-overlay.jsonl` |
| **Per-pixel alpha** through `UpdateLayeredWindow(ULW_ALPHA)` | **Pass with a compositing manager** (xcompmgr standing in for DWM): the game shows unchanged through alpha 0; the panel background is the exact alpha-180 blend, 20,43,73. **Without one, Wine draws alpha as 1 bit**: alpha-0 pixels are cut out with an X shape, and the rest is drawn opaque | [03](../verification/phase1/s6-win32/s6-win32-xvfb-03-reading.png), [02](../verification/phase1/s6-win32/s6-win32-xvfb-02-reading-no-compositor.png) |
| **Topmost** over a borderless, monitor-sized game | **Pass.** It stays above after 28 clicks on the game (Win32 z-order and pixels). A later game that is itself `WS_EX_TOPMOST` covers it, as on Windows. **Re-asserting on `EVENT_SYSTEM_FOREGROUND` alone is racy**; that event plus a 250 ms z-order check restored it in every run | [06](../verification/phase1/s6-win32/s6-win32-xvfb-06-after-clicks.png), [07](../verification/phase1/s6-win32/s6-win32-xvfb-07-topmost-game-covers.png), `windows-*.json` |
| **Reading mode is click-through** except at the grip | **Pass** with the `split` strategy: 7/7 cases, including clicks right after a jump. The other four strategies fail at least one case (table in §4) | `xvfb-hit-matrix.tsv` |
| **Focus never moves** | **Pass.** 0 activations of the overlay in 29 button presses on it, 5 of them drags. The game logged `GetForegroundWindow() == game` on every click and key. Typed keys reach it. **Under Wine, `WS_EX_NOACTIVATE` alone does not stop a click from activating; the `MA_NOACTIVATE` answer does** | `xvfb-game-GAME.jsonl`, `xvfb-fg-defwindowproc.json` |
| **Arrange mode takes the click** without activating, and drags | **Pass.** Every strategy got the panel click and dragged it 200 px; the game got none of those clicks | [05](../verification/phase1/s6-win32/s6-win32-xvfb-05-arrange-dragged.png), `xvfb-drag-*.json` |
| **Multi-monitor**: choose a monitor, move between monitors | **Pass** on two RandR outputs: `active` picks the foreground game's monitor, and the same HWND moves to the other monitor and back (by index and by `\\.\DISPLAY2`). Click-through works on both | [10](../verification/phase1/s6-win32/s6-win32-multi-10-active-monitor.png), [11](../verification/phase1/s6-win32/s6-win32-multi-11-moved-to-monitor-0.png) |
| **Per-Monitor V2 DPI** | **Pass at 144 DPI (150%)**: physical rects, panel and grip ×1.5, click-through unchanged. Wine gives every monitor the same DPI, so mixed DPI and `WM_DPICHANGED` are untested | [12](../verification/phase1/s6-win32/s6-win32-multi-12-dpi-144.png), `multi-monitors-144*.json` |
| **`SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)`** | **Not implemented in Wine 11.** It returns `FALSE` with `ERROR_NOT_ENOUGH_MEMORY` (a stub); `GetWindowDisplayAffinity` always says `WDA_NONE`. A GDI screen capture from inside Wine contains the overlay | [04](../verification/phase1/s6-win32/s6-win32-xvfb-04-gdi-capture.png), `xvfb-overlay.jsonl` (`affinity`) |

Totals: `xvfb` 67/67 checks (58 behaviour + 9 screenshot-not-blank), `multi` 21/21 (18 + 3). Checks named `wine: …` assert where Wine differs from Windows. They hold today; on Windows they should fail or not apply.

**Proven:** the Win32 calls the backend needs work together. A layered, topmost, never-activated overlay with per-pixel alpha, a click-through body and a clickable grip is buildable from the draft API's concepts, as Wine emulates Windows. Wine runs real `user32`/`win32u` window management for z-order, activation, hit-testing and message routing. The best strategy for the input region is measured, not guessed.

**Not proven, and only a Windows machine can prove it:** see [What Wine does not emulate](#what-wine-does-not-emulate-faithfully). In short:
- DWM;
- exclusive fullscreen and independent flip;
- display affinity;
- `WS_EX_NOACTIVATE` honoured on its own;
- the low-level-hook race;
- mixed DPI.

## 1. What ran

| Component | Version |
|---|---|
| Wine | 11.0, nixpkgs `wine64` (the `.#windows` shell's), `/nix/store/iqz6znvs…-wine64-11.0`, via `spikes/hooked-wine/toolchain.nix` |
| X server (`xvfb`) | Xvfb, X.Org 21.1.24, display `:230`, one 1280×800 screen |
| X server (`multi`) | rootless Xorg 21.1.24 with xf86-video-dummy 0.4.1, display `:231`. Two RandR outputs: DUMMY0 1280×800 at 0,0 (primary) and DUMMY1 1024×768 at 1280,0 |
| DWM stand-in | xcompmgr 1.1.10 (started after screenshot 02) |
| Window manager | none, so Wine does all window management itself |
| Wine mode | no virtual desktop: one X window per top-level window |
| Prototype | Rust 1.99, `windows-sys` 0.61.2, `x86_64-pc-windows-gnu`. Hashes of the three `.exe` files are in each `*-summary.txt` |
| Sandbox | `spikes/hooked-wine/scripts/sandbox.sh` (private network, PID, `/dev`, `/tmp`; no buses) with its `env.sh` (scratch `WINEPREFIX`, `HOME`, XDG dirs) |

**Why a dummy-driver Xorg for two monitors.** Xvfb has a single RandR output, and `xrandr --setmonitor` had no effect on it. Wine 11 builds monitors from RandR 1.4 CRTCs. Without RandR (`UseXRandR=N`) it falls back to Xinerama, and then it reported the second head of a two-head Xephyr as `[0,0,1280,800]`, the primary's rect. That was an exploration result, not committed evidence. The dummy driver has 16 RandR outputs and runs rootless inside the sandbox ([`xorg-dummy.conf`](../../spikes/win32-overlay/scripts/xorg-dummy.conf)).

### The three programs

- **`iwr-w32-overlay.exe`** is the prototype. `run` creates the surface; `ctl VERB` drives a running one over `WM_COPYDATA`. The verbs:
  - `arrange`, `read`;
  - `hit S`, `grip`, `panel`, `monitor`;
  - `reassert`, `affinity`, `mouseactivate`;
  - `status`, `quit`.

  Every state change and input event goes to a JSON-lines log, stamped with QPC, which under Wine 11 is `CLOCK_MONOTONIC`.
- **`iwr-w32-game.exe`** is the "game": a solid-colour window, optionally a borderless monitor-sized `WS_POPUP` and optionally `WS_EX_TOPMOST`. It logs every click and key, `WM_ACTIVATE`, `WM_ACTIVATEAPP`, `WM_NCACTIVATE`, `WM_SETFOCUS` and `WM_KILLFOCUS`. It samples `GetForegroundWindow()` every 50 ms and logs each change. Each click and key also records whether the game was foreground at that moment.
- **`iwr-w32-probe.exe`** prototypes the ROADMAP's L2 window-property tests:
  - z-order (`EnumWindows`);
  - `WindowFromPoint`;
  - the foreground window;
  - monitors and DPI;
  - GDI screen capture pixels (`BitBlt`, with and without `CAPTUREBLT`).

## 2. How the draft API maps onto Win32

| Draft API (`OverlaySurfaceSpec`) | Win32 in this prototype | Measured under Wine | Needs Windows |
|---|---|---|---|
| `namespace` | Window class `IwrW32Overlay`, title `iwannaread-overlay` | `FindWindowW` by class drives `ctl` | — |
| `anchor` (all four), `margins` (0), `size` (`None`) | **Positions, not anchors.** The window rect is the monitor's `rcMonitor`. It is not `rcWork`, because fullscreen games cover the taskbar. Margins would inset that rect. The panel is drawn inside, at the subtitle default (bottom centre, 70% wide, 8% up) | Rect = monitor on one and two monitors, at 96 and 144 DPI | Auto-hide taskbar, work-area changes |
| `layer: Overlay` | `WS_EX_TOPMOST` plus `SetWindowPos(HWND_TOPMOST, SWP_NOACTIVATE)` at show. **Re-assert** on `EVENT_SYSTEM_FOREGROUND` (`SetWinEventHook`, out of context) **and** a 250 ms check: is any visible foreign window above us and overlapping? | Above a normal fullscreen game. A later topmost game covers it, and the re-assertion restores it in the Win32 z-order | Exclusive fullscreen, independent flip / MPO, the DWM topmost behaviour |
| `keyboard: None` | `WS_EX_NOACTIVATE`, **`WM_MOUSEACTIVATE` → `MA_NOACTIVATE`**, `SW_SHOWNOACTIVATE`, `WS_EX_TOOLWINDOW` (no taskbar or Alt-Tab entry) | 0 activations. With `DefWindowProc` answering instead, one click activates the overlay | `WS_EX_NOACTIVATE` alone, which Microsoft documents as enough |
| `input_region: Empty` | `WS_EX_LAYERED \| WS_EX_TRANSPARENT` | Every click reaches the game | — |
| `input_region: Rects` | **`split`**: the visual surface keeps `WS_EX_TRANSPARENT`. Each rectangle gets its own small owned popup: `WS_EX_LAYERED \| TOPMOST \| NOACTIVATE \| TOOLWINDOW`, alpha 1/255. It is moved with the panel and raised explicitly | 7/7 click cases, 2 monitors, 144 DPI, drag | Alpha 1/255 hit-testing on DWM, z-order of owned windows |
| `output: Active` / `Named` | `EnumDisplayMonitors` + `GetMonitorInfoW(MONITORINFOEXW)`. Active = `MonitorFromWindow(GetForegroundWindow())`. Named = `szDevice` (`\\.\DISPLAY2`). Changing it = `SetWindowPos` of the **same HWND** | Active picked the game's monitor; moves by index and by name | Name stability across hotplug, `WM_DISPLAYCHANGE` |
| Scale | `SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2)`, `GetDpiForMonitor(MDT_EFFECTIVE_DPI)`, `WM_DPICHANGED` (re-fit to the monitor, re-render) | 96 and 144 DPI. A DPI-unaware process sees virtualized rects (853×533) | Mixed DPI; `WM_DPICHANGED` |
| `exclude_from_capture` | `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)`, read back with `GetWindowDisplayAffinity` | Wine stub: `FALSE`, error 8; reads back `WDA_NONE`; GDI capture shows the overlay | Everything |
| Transparency | Premultiplied BGRA DIB → `UpdateLayeredWindow(ULW_ALPHA)`. Text is GDI-rendered into a scratch DIB, then composited by coverage | Exact blend with a compositing manager | DWM; the DirectComposition swapchain path of ROADMAP S7 |

The Win32 backend draws everything on the CPU and pushes the whole monitor-sized DIB on each change: 4 MB at 1280×800, 33 MB at 4K. That is fine for a prototype. The real backend is the DirectComposition swapchain of ROADMAP S7.

## 3. Transparency and per-pixel alpha

| Configuration | Transparent area | Panel background (alpha 180 over 40,120,200) | Grip (alpha 230) |
|---|---|---|---|
| No compositing manager ([02](../verification/phase1/s6-win32/s6-win32-xvfb-02-reading-no-compositor.png)) | 40,120,200 (game) | **8,8,14**: the premultiplied colour, unblended | — |
| xcompmgr ([03](../verification/phase1/s6-win32/s6-win32-xvfb-03-reading.png)) | 40,120,200 (game), exact | **20,43,73**: expected 20,43,73 | 233,137,20 (expected 234,138,20) |

How Wine does it ([`x11-windows.txt`](../verification/phase1/s6-win32/s6-win32-xvfb-x11-windows.txt)):
- the layered window's X window becomes **32-bit ARGB**;
- `winex11` also sets an X **bounding shape** built from the alpha-0 pixels (`dlls/winex11.drv/bitblt.c:1845`).

With a compositing manager the result is true per-pixel alpha. Without one, alpha is binary: alpha-0 pixels are cut out, and every other pixel shows its premultiplied colour opaque. Screenshot 02 shows a side effect: the `split` grip's input window (alpha 1/255) is a **black square** without a compositing manager. It is invisible with one (03). Windows always composites (DWM cannot be turned off since Windows 8), so only the composited result is relevant.

## 4. The input region: five hit-testing strategies

Each strategy was switched on in a running overlay (`ctl hit S`), with the grip as Reading mode's input region and the panel as Arrange mode's. Every click is recorded on both sides (game log and overlay log). Hovered clicks rest the pointer 0.5 s first. **Jump** clicks move from the transparent area and click at once, 3 times. `WindowFromPoint` comes from the probe, a third process.

| Case (expected) | `alpha` | `nchittest` | `poll` (15 ms) | `llhook` (`WH_MOUSE_LL`) | **`split`** |
|---|---|---|---|---|---|
| Reading, panel body (game) | overlay ✗ | **nobody** ✗ | game | game | game |
| Reading, transparent area (game) | game | game | game | game | game |
| Reading, grip (overlay) | overlay | overlay | overlay | overlay | overlay |
| Reading, jump onto grip ×3 (overlay) | overlay | overlay | **game** ✗ | **game** ✗ | overlay |
| Reading, jump onto body ×3 (game) | overlay ✗ | nobody ✗ | game | game | game |
| Arrange, panel (overlay) | overlay | overlay | overlay | overlay | overlay |
| Arrange, outside the panel (game) | game | game | game | game | game |
| **Requirement met** | 5/7 | 5/7 | 6/7 | 6/7 | **7/7** |
| `WindowFromPoint` at body / grip | overlay / overlay | overlay / overlay | game / overlay | game / overlay | game / **input window** |

Each strategy, and why it behaves so:
- **`alpha`** drops `WS_EX_TRANSPARENT` and relies on layered-window hit-testing. Windows documents that alpha-0 pixels let mouse messages through. Wine gets the same result through the X bounding shape: in `server/queue.c:1836`, the X window that received the click wins. **It cannot express "visible but click-through"**: the panel's alpha-180 pixels take every click in Reading mode. It would suffice for Arrange (input region = drawn panel), but not for a grip in Reading mode. `WindowFromPoint` still names the overlay over alpha-0 pixels, so the two disagree under Wine.
- **`nchittest`** drops `WS_EX_TRANSPARENT` and answers `WM_NCHITTEST` with `HTTRANSPARENT` outside the rectangles. Windows documents `HTTRANSPARENT` as passing only to windows *of the same thread*. Under Wine, the click on the panel body **reaches nobody**: `win32u/message.c:2598–2601` drops a hardware message whose new target belongs to another thread. Either way the game never gets it, so this strategy is out.
- **`poll`** and **`llhook`** toggle `WS_EX_TRANSPARENT` when the pointer enters or leaves an input rectangle, from a 15 ms `GetCursorPos` timer or a low-level mouse hook. Both are right once the pointer has rested. Both **lose a click made right after the pointer jumps onto the grip** (3/3 to the game). Under Wine the click is routed by the X server, through the input shape Wine derives from `WS_EX_TRANSPARENT` (`winex11.drv/window.c:547`). That shape updates after the motion has already been delivered. On Windows, `LowLevelMouseProc` runs before an event is posted to a thread's queue, so `llhook` may not race there. Unverified.
- **`split`** never toggles anything. The visual surface is always `WS_EX_TRANSPARENT`, and each input rectangle is a small window of its own, which plain hit-testing finds. It met all 7 cases, and also both monitors and 144 DPI (`multi-hit-matrix.tsv`). During drags the input window moves with the panel and keeps the mouse capture. Two details:
  - the input windows use alpha 1/255, because alpha 0 would let clicks through on Windows;
  - they are raised with `HWND_TOPMOST` explicitly after creation and on every re-assertion. In one exploratory run Wine left the owned input window below its owner; Windows documents that an owned window is always above its owner. With the explicit raise, every input window was above the visual surface (`below_owner_after_raise: false`).

## 5. Topmost

| Step | Win32 z-order (`probe windows`) | Screen |
|---|---|---|
| Overlay started over the fullscreen `GAME` | overlay above game | panel visible ([03](../verification/phase1/s6-win32/s6-win32-xvfb-03-reading.png)) |
| After 28 game clicks (each a potential activation) | still above | panel visible ([06](../verification/phase1/s6-win32/s6-win32-xvfb-06-after-clicks.png)) |
| A `WS_EX_TOPMOST` fullscreen game starts and activates, re-assertion off | **game above overlay**: same band, the later activated one wins, as on Windows | red ([07](../verification/phase1/s6-win32/s6-win32-xvfb-07-topmost-game-covers.png)) |
| Same, re-assert on `EVENT_SYSTEM_FOREGROUND` only | The event fired and the overlay raised itself 1 ms later. 1.5 s later it was **below** the game again: the game's activation finished after our raise | `xvfb-windows-event-only.json` |
| Same, event **plus** the 250 ms z-order check | Overlay and input window **above** the game. The log shows the event raise losing, then "covered by GAME2c" fixing it. `WindowFromPoint` at the grip names the input window | ([08](../verification/phase1/s6-win32/s6-win32-xvfb-08-reasserted-x-stacking.png)), `xvfb-windows-reasserted.json` |

Screenshot 08 shows a **Wine presentation limit, not a Win32 one**. With no window manager, `winex11` raises an X window only when it becomes the top visible Win32 window, and only once (`window.c:2140` and the early return at `1423`). So X stacking does not follow later re-raises: the screen stays red at the panel while the Win32 z-order has the overlay on top. One detail confirms the rule: only the grip's input window, which became the top Win32 window, was restacked in X; it is the faint square in 08. Clicks follow X, so they follow the screen. A game started *after* the overlay is covered in the same way under Wine, though the Win32 z-order is right (lab observation). On Windows, DWM composes the Win32 z-order directly.

When the topmost game exited, Wine left **no** foreground window (`fg-after-topmost-games.json`); the overlay never became foreground. Windows documents that it does not bring a `WS_EX_NOACTIVATE` window to the foreground when the foreground window closes.

## 6. Focus and keyboard

From the start of the strategy matrix to the end of the typing tests (`xvfb-game-GAME.jsonl`):
- **Clicks and drags.** The overlay took 29 button presses (7 of them through input windows), 5 of them drags that moved the panel.
- **The game.** It logged no `foreground` change, no `WM_ACTIVATE(WA_INACTIVE)`, no `WM_KILLFOCUS` and no `WM_NCACTIVATE(FALSE)`. Every one of its clicks and keys logged `GetForegroundWindow() == GAME`.
- **The overlay.** Its counters at the end of the typing tests: `activate 0, setfocus 0, ncactivate 0, keydown 0, mouseactivate 29`.
- **Typing.** Keys typed right after clicking the overlay (`s6win`) reached the game.

Two Wine-specific findings:
- **Without a window manager, keys typed with the pointer over the overlay's input window are lost.** The X focus is PointerRoot (`XGetInputFocus` returns 1), so X sends the key to the window under the pointer. wineserver then queues it on *that window's* thread (`server/queue.c:1926`), and that thread has no focus, because the overlay is never activated. The key `lost` never arrived; `kept`, typed after `xdotool windowfocus` on the game's X window (what a window manager does), did. Windows sends keys to the foreground thread, so this does not apply there.
- **`WS_EX_NOACTIVATE` alone is not enough under Wine.** With `ctl mouseactivate default`, `DefWindowProc` answers `WM_MOUSEACTIVATE`, and Wine returns `MA_ACTIVATE` whatever the extended style (`win32u/defwnd.c:2569–2578`). One Arrange click then made the overlay's input window the foreground window, and the game lost focus (`fg-defwindowproc.json`). Microsoft documents `WS_EX_NOACTIVATE` as preventing exactly this. The backend should answer `MA_NOACTIVATE` anyway; it costs nothing.

## 7. Multi-monitor and DPI

| Check | Result |
|---|---|
| Monitors | `\\.\DISPLAY1` [0,0,1280,800] primary, `\\.\DISPLAY2` [1280,0,1024,768], 96 DPI each |
| `--monitor active` with the foreground game on DISPLAY2 | Window rect [1280,0,1024,768]; panel 716×170 at the bottom centre of DISPLAY2, blended over that game ([10](../verification/phase1/s6-win32/s6-win32-multi-10-active-monitor.png)) |
| Click-through on DISPLAY2 (`split`) | body → game, grip → overlay, Arrange panel → overlay, outside → game |
| `ctl monitor 0` | **Same HWND**, rect [0,0,1280,800], panel over GAME-M0 (blend 20,55,40) ([11](../verification/phase1/s6-win32/s6-win32-multi-11-moved-to-monitor-0.png)). The grip's input window moved too: body → GAME-M0, grip → overlay |
| `ctl monitor \\.\DISPLAY2` | Back to [1280,0,1024,768] |
| LogPixels 144, Per-Monitor V2 process | System DPI 144; both monitors 144; rects physical |
| LogPixels 144, DPI-unaware process | Virtualized: [0,0,853,533] and [853,0,683,512] |
| Overlay at 144 DPI | `GetDpiForWindow` 144; panel height 255 (170 × 1.5), grip 54 (36 × 1.5) ([12](../verification/phase1/s6-win32/s6-win32-multi-12-dpi-144.png)); body → game, grip → overlay |

At 144 DPI the source line is cut with an ellipsis, because the panel is only 716 px wide. That is a cosmetic artifact of the prototype's fixed layout.

## 8. Display affinity

`SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)` returned `FALSE` with `GetLastError() == 8` (`ERROR_NOT_ENOUGH_MEMORY`). `GetWindowDisplayAffinity` returned `TRUE` with `WDA_NONE`. Both are stubs in Wine 11.0:
- `dlls/user32/win.c:1610`: `FIXME … stub`, then `SetLastError(ERROR_NOT_ENOUGH_MEMORY); return FALSE`;
- `dlls/win32u/window.c:6451`: always `WDA_NONE`.

A GDI capture of the screen from inside Wine contains the overlay, with and without `CAPTUREBLT` ([04](../verification/phase1/s6-win32/s6-win32-xvfb-04-gdi-capture.png), `gdi-pixels.json`). Nothing about exclusion is proven here.

Microsoft documents that `WDA_EXCLUDEFROMCAPTURE` needs Windows 10 2004 or later, and that earlier versions treat it as `WDA_MONITOR` (black in captures). It also works only while DWM composes. The call can therefore fail or degrade on a supported OS, and the result must be checked.

## What Wine does not emulate faithfully

| Area | Under Wine (this run) | What only a real Windows machine can show |
|---|---|---|
| **DWM** | xcompmgr composites X windows. Without it, alpha is 1-bit | DWM composition of layered windows; its cost; Acrylic |
| **Exclusive fullscreen** | Not emulated: a "fullscreen" game here is a monitor-sized window. No DXGI `SetFullscreenState`, no flip-model presentation | Whether the overlay shows over exclusive and flip-model fullscreen (ROADMAP Phase 3 expects "unsupported" for exclusive). Independent flip and MPO (PresentMon, ROADMAP S7) |
| **Display affinity** | Stub (§8) | `WDA_EXCLUDEFROMCAPTURE` against WGC, DXGI duplication and GDI; the pre-2004 fallback |
| **Hit-testing** | Wine routes clicks through X (input and bounding shapes) and its server, not win32k's raw input thread. The `poll`/`llhook` races are measured on that path | Whether `WH_MOUSE_LL` avoids the race; alpha-1/255 hit-testing; `HTTRANSPARENT` cross-process |
| **Activation** | Wine ignores `WS_EX_NOACTIVATE` on click (§6) and activates nothing when the foreground window exits | Windows' own `WS_EX_NOACTIVATE` behaviour and its foreground-lock rules |
| **Keyboard routing** | With PointerRoot X focus, keys over the overlay are dropped (§6) | Keys always go to the foreground thread (expected, not measured) |
| **Z-order presentation** | The X stacking lags the Win32 z-order with no window manager (§5). An owned window was once left below its owner | DWM composes the Win32 z-order; owned windows stay above their owner |
| **DPI** | One DPI for every monitor; `WM_DPICHANGED` never sent | Mixed-DPI monitors, `WM_DPICHANGED` during a monitor move, scale changes at runtime |
| **Anything else** | — | Games running elevated (UIPI), anti-cheat, Smart App Control, ARM64, HDR, multi-GPU |

## Proposed API changes

These are for `docs/surface-api.md`, together with the AppKit half's findings.

1. **Win32 input regions are separate windows.** This settles "pointer poll versus a separate small window for the grip" in favour of the window. Keep `InputRegion::Rects`, but state that a backend may realize it with auxiliary input surfaces, one per rectangle. The visual surface stays click-through. Two constraints follow:
   - the rectangle count stays small (a grip, a panel, a toolbar; say at most 8);
   - rectangles are axis-aligned in surface coordinates.

   Evidence: `split` 7/7; `poll`/`llhook` 6/7 with a race; `alpha` and `nchittest` 5/7 (§4).
2. **`output` becomes changeable at runtime** (`set_output(OutputSelector)`), and the backend chooses how. On Win32 the same HWND moves to the other monitor with `SetWindowPos`; no re-creation is needed (§7). Layer-shell re-creates the surface. This settles the Win32 side of "one surface per output versus re-creating".
3. **Outputs carry a scale.** Add `scale: f32` to `placement::Output`. Keep the placement math in logical pixels, and let the Win32 backend convert. Under Per-Monitor V2 every rect it sees is physical (1280×800 at 144 DPI), while a DPI-unaware process sees 853×533 (§7). Document that `Named` output names on Windows are GDI device names (`\\.\DISPLAYn`). Whether they survive hotplug is untested, so persist a monitor by geometry plus name.
4. **`exclude_from_capture` reports an outcome**, for example `CaptureExclusion::{Excluded, BlackedOut, NotExcluded}`, readable after the surface is created. The self-OCR guard needs to know whether an output capture contains the overlay. `SetWindowDisplayAffinity` can fail outright (Wine) or black out instead (before Windows 10 2004), and it needs DWM (§8).
5. **`Layer::Overlay` is best effort on Win32, and the re-assertion is the backend's job.** It re-raises on a foreground change **and** checks the z-order after it; the event alone lost the race (§5). Two additions:
   - a `stacking: Guaranteed | BestEffort` field in a backend capability struct, so the UI can say "exclusive fullscreen is not supported" where that applies;
   - the backend raises its input surfaces explicitly as well, never relying on owned-window ordering.
6. **`KeyboardInteractivity::None` on Win32 means `WS_EX_NOACTIVATE` plus `MA_NOACTIVATE` plus `SW_SHOWNOACTIVATE`.** Document all three (§6). **`OnDemand` has no Win32 equivalent that keeps the game focused**: on Win32 it means activating the overlay, and the game loses focus, as the `DefWindowProc` run shows. Text entry should therefore go to a normal window (the settings window), and the overlay spec should allow only `None`.
7. **Anchors are relative to the whole output**: `rcMonitor`, the layer-shell surface ignoring exclusive zones. Add an explicit `avoid_reserved_areas: bool` (work area / exclusive zones) for placements that should clear the taskbar. Today it is implicit, and the two platforms differ.
8. **Transparency.** No API change. Add a rule: per-pixel alpha needs a compositor. DWM always provides one on Windows 8+, but Wine without a compositing manager does not (§3). Real Win32 rendering is the DirectComposition path (ROADMAP S7), not `UpdateLayeredWindow`.

## Reproduce

From the repo root. Each variant takes about 1.5 to 3 minutes; the first build compiles `windows-sys` only.

```sh
nix develop -c spikes/win32-overlay/scripts/run.sh xvfb     # 67 checks, display :230 → docs/verification/phase1/s6-win32/s6-win32-xvfb-*
nix develop -c spikes/win32-overlay/scripts/run.sh multi    # 21 checks, display :231 → s6-win32-multi-*
# build only:
nix develop .#windows -c cargo build --manifest-path spikes/win32-overlay/Cargo.toml --target x86_64-pc-windows-gnu
```

`run.sh` does the following:
- builds into `/tmp/claude-1000/iwr-s6w-target` (off the home disk);
- resolves Wine, xcompmgr, xrandr, xdpyinfo, Xorg and the dummy driver from the locked nixpkgs;
- runs [`inner.sh`](../../spikes/win32-overlay/scripts/inner.sh) inside the hooked-wine sandbox with a fresh prefix in `/tmp/claude-1000/iwr-s6w-<variant>/`;
- copies the evidence, runs `oxipng` and prints one PASS/FAIL line per check, with the INFO lines in between.

Every screenshot must also have a pixel standard deviation above 0.02, and I looked at every image. `S6_DISPLAY` overrides the display number (230/231). The exploratory runs used 232–235.

## Files

All in `docs/verification/phase1/s6-win32/`, prefixed `s6-win32-xvfb-` or `s6-win32-multi-`.

| File | What it proves |
|---|---|
| `summary.txt` | Versions, binary hashes, every check and INFO line, the result |
| `hit-matrix.tsv`, `hit-matrix.txt` | Every click: strategy, case, point, expected, who got it, `WindowFromPoint`, ok/differs (§4, §7) |
| `overlay.jsonl` (`overlay-96dpi.jsonl`) | The overlay's own log: start (DPI awareness, monitors), `affinity`, `status` (styles, rects, z-order above, counters), clicks, drags, toggles, raises, `winevent_foreground`, input windows |
| `game-*.jsonl` | Each game's log: clicks and keys with `fg_self`, activation and focus messages, foreground changes |
| `windows-*.json`, `wfp-*.json`, `fg-*.json` | Win32 z-order, `WindowFromPoint` and `GetForegroundWindow` at each step (`wfp.json` is the last hovered `WindowFromPoint`) |
| `monitors*.json` | `EnumDisplayMonitors` and DPI: 96, 144, and DPI-unaware at 144 |
| `gdi-pixels.json`, `gdi-capture.json`, `04-gdi-capture.png` | A GDI screen capture inside Wine still contains the overlay |
| `x11-windows.txt` | How Wine maps the overlay to X: depth 32, bounding shape, WM hints |
| `drag-*.json` | The `drag_end` of each strategy: the panel 200 px higher |
| `driver.log`, `ctl.log`, `xdpyinfo.txt`, `xrandr-monitors.txt` | Timestamps of every step; X server and RandR setup |
| `xvfb-01-game-only.png` | The fullscreen game alone |
| `xvfb-02-reading-no-compositor.png` | Reading mode with no compositing manager: 1-bit alpha, the black input window over the grip |
| `xvfb-03-reading.png` | Reading mode composited: per-pixel alpha, grip, text |
| `xvfb-05-arrange-dragged.png` | Arrange mode (border) after dragging the panel 200 px up; the game shows 28 clicks, `fg=self` |
| `xvfb-06-after-clicks.png` | Overlay still on top after 28 game clicks; the game shows `typed="s6winkept"` (`lost` was dropped, §6) |
| `xvfb-07-topmost-game-covers.png` | A later topmost game covers the overlay (no re-assertion) |
| `xvfb-08-reasserted-x-stacking.png` | After the re-assertion: the Win32 z-order is right, the X stacking is not (Wine, §5) |
| `xvfb-09-final.png` | After `quit`: the game alone, foreground |
| `multi-10-active-monitor.png` | The overlay on the foreground game's monitor (DISPLAY2) |
| `multi-11-moved-to-monitor-0.png` | The same window moved to DISPLAY1 |
| `multi-12-dpi-144.png` | 150% scaling: panel and grip ×1.5 |

## Limits

- **One synthetic game**: GDI, no Direct3D, no flip-model swapchain, no real engine.
- **Plain Wine 11 on X with no window manager.** That is the configuration where Wine does all window management itself, closest to Windows' own rules. With a window manager, X focus and stacking would follow the WM (two of the Wine-only findings would disappear), but Wine's activation and z-order would be shared with it.
- **xcompmgr is not DWM.** It only shows that the alpha Wine produces is correct.
- **Strategy results are one run each**, 3 jump clicks per case. The races are timing-dependent; the `split` result does not depend on timing.
- **The prototype is single-threaded GDI and CPU blending**: no DirectComposition, no performance measurement.
- **Exploration results not in the committed evidence**: the Xinerama fallback's wrong second-monitor rect (§1), an owned input window created below its owner, and a game started after the overlay covering it in X. Each is described where it is used.
