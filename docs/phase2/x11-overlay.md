# X11 overlay backend (Phase 2)

Status 2026-12-02: **iwannaread runs end to end on an X11 session.** On Openbox + picom, `iwannaread run` reads a fullscreen X11 game through X11 window capture, draws the translation in the X11 overlay (subtitle bar and in place), takes its toggle-arrange hotkey through `XGrabKey`, pauses and resumes, and never reads its own drawing (27/27, also with the iwr-novel mini game). The overlay alone passes 29/29 on Openbox and 47/47 on GNOME 50.4 (Mutter + XWayland) over a fullscreen Wayland game and a fullscreen X11 game. The Openbox drag failure seen at load 140 was the load, not the code (below). The Wayland e2e still pass (shell 29/29, area on sway 55/55).

Design: ADR [`docs/decisions/0001-x11-backend-inside-iced-layershell.md`](../decisions/0001-x11-backend-inside-iced-layershell.md). The backend is in the vendored iced_layershell (`third_party/iced_layershell/src/x11/`, patch `patches/exwlshelleventloop/0004-x11-backend.patch`, documented in `third_party/layershellev/README.iwannaread.md`). The app only picks it: `iwr_surface::detect` → `overlay::use_backend` (`crates/app/src/main.rs`, `run.rs`).

## What the backend does

- One depth-32 TrueColor window per `NewLayerShell`, built from the S1 recipe: `_NET_WM_WINDOW_TYPE_UTILITY`; `_NET_WM_STATE` ABOVE, STICKY, SKIP_TASKBAR, SKIP_PAGER; `WM_HINTS` input=False; `WM_PROTOCOLS` = `WM_DELETE_WINDOW` only; `_NET_WM_USER_TIME` 0; no decorations; `USPosition` with min = max size.
- Placement: the layer-shell anchors, margins and size on the RandR monitor's rectangle (`x11/geometry.rs::place`), in logical pixels at `Xft.dpi / 96`, then root pixels. Outputs reach the app through `output_layout_subscription` in logical pixels. `RESOURCE_MANAGER` changes rescale at runtime.
- `SetInputRegion` → XShape input shape from `ActionCallback::rects()`. On Mutter a region that grows on a mapped, managed window is applied by withdrawing (wait for `WM_STATE` Withdrawn) and re-mapping (S1).
- Override-redirect: by default everywhere but Mutter (`IWR_X11_OVERRIDE_REDIRECT=1|0` forces it). The window re-raises itself when another top-level is mapped, restacked or activated. Needed because Openbox stacks a focused fullscreen window above ABOVE windows (the managed control below).
- Rendering: iced_wgpu (premultiplied alpha), driven through `UserInterface` as in S7; never tiny-skia. Without a 32-bit visual the backend returns an error. Without a compositing manager it warns (`_NET_WM_CM_S<n>` has no owner): the X server then shows the ARGB window opaque.

## How it was tested

`scripts/e2e/x11-overlay.sh <display> <out>` (displays 270–275): the shared X11 session script (`scripts/x11/session.sh`: Xvfb 1280×800 with `-noreset`, otherwise root properties vanish when the last client leaves; `Xft.dpi` set in `RESOURCE_MANAGER`; Openbox from the flake's `$IWR_OPENBOX`), picom (`$IWR_PICOM`) (`--backend xrender`), a private D-Bus, `iwr-stimulus --fullscreen` as the game, `iwannaread overlay` (its built-in demo line). Input through `xdotool` (XTEST); window facts through `tools/x11-probe` (`iwr-x11-probe`, read-only JSON); screenshots with `import -window root`. Mesa ran with software rendering (Xvfb has no DRI3).

```sh
TMPDIR=$PWD/.cache/tmp nix develop -c scripts/e2e/x11-overlay.sh 270 .cache/x11-e2e/final
IWR_X11_OVERRIDE_REDIRECT=0 … scripts/e2e/x11-overlay.sh 270 .cache/x11-e2e/managed
IWR_X11_E2E_NO_PICOM=1 … scripts/e2e/x11-overlay.sh 271 .cache/x11-e2e/nopicom
IWR_X11_E2E_DPI=120 … scripts/e2e/x11-overlay.sh 272 .cache/x11-e2e/dpi120
```

Each evidence directory has `checks.txt` (every PASS/FAIL line), `results.json`, `pixels.txt` (pixel probes), `probe-reading.json` (the X server's view in Reading mode) and `backend.log` (the backend's log lines).

## Results

### Openbox + picom, default (override-redirect): 29/29 — [`openbox/`](../verification/phase2/x11/openbox/)

- [`00-game-alone.png`](../verification/phase2/x11/openbox/00-game-alone.png): the fullscreen stimulus before the overlay starts; the reference for the pixel probes.
- [`01-reading.png`](../verification/phase2/x11/openbox/01-reading.png): the translation panel over the game's text box in Reading mode. Proves real transparency: the game shows through everywhere outside the panel (4 probes unchanged against 00), and the panel's backplate darkens the game pixel without hiding it (266,698: 29,31,64 → 17,20,37); the Japanese line shows through it. The X server reports a 32-bit TrueColor window with ABOVE, SKIP_TASKBAR, SKIP_PAGER, UTILITY, `WM_HINTS` input=False, covering 0,0 1280×800, with an input shape of only the grip (628,599 24×25 for the logical 628,599.6 24×24). A click on the panel body reached the game (its click count went up, the overlay's did not) and keys typed with the pointer over the panel reached the game.
- [`02-arrange.png`](../verification/phase2/x11/openbox/02-arrange.png): `ctl arrange`: handles and the toolbar. The input shape is the whole window; a click on the panel was taken by the overlay and the game's count stayed at 1 (the Reading click).
- [`03-arrange-dragged.png`](../verification/phase2/x11/openbox/03-arrange-dragged.png): an 8-step XTEST drag moved the panel from y 600 to 300. The game kept the input focus and stayed the active window through Arrange and the drag; back in Reading the shape shrank to the grip.
- [`04-after-game-raised.png`](../verification/phase2/x11/openbox/04-after-game-raised.png): after `xdotool windowactivate` + `windowraise` on the game, the overlay is still the top window and still drawn.
- [`05-second-game-mapped.png`](../verification/phase2/x11/openbox/05-second-game-mapped.png): a second fullscreen window mapped after the overlay started: the overlay re-raised itself (`x11 re-raised` in `backend.log`) and stays on top.
- The game's log has no `focused=false` from the overlay's start to the second game: the overlay never took focus.

### Openbox, managed (`IWR_X11_OVERRIDE_REDIRECT=0`): 20 pass, 8 fail, as expected — [`openbox-managed/`](../verification/phase2/x11/openbox-managed/)

- [`01-reading-covered.png`](../verification/phase2/x11/openbox-managed/01-reading-covered.png): the same run as a managed ABOVE window: the focused fullscreen game covers the overlay completely (no panel). [`05-second-game-mapped.png`](../verification/phase2/x11/openbox-managed/05-second-game-mapped.png): likewise after a second game. The failures are the stacking, drawing and Arrange-click checks that need the overlay on top; the window properties, transparency-away-from-panel, click-through and focus checks pass. This is why override-redirect is the default outside Mutter. (On GNOME S1 found the opposite: Mutter keeps ABOVE windows over a fullscreen one, so managed stays the GNOME default; not re-verified with this backend yet.)

### Openbox without a compositing manager (`IWR_X11_E2E_NO_PICOM=1`): 28 pass, 1 fail, as expected — [`openbox-no-compositor/`](../verification/phase2/x11/openbox-no-compositor/)

- [`01-reading-black.png`](../verification/phase2/x11/openbox-no-compositor/01-reading-black.png): the screen is black except the panel: without a compositor the ARGB window is shown opaque. The transparency check fails, everything else passes. `backend.log` shows the new warning (`compositing=false`). Users on a bare X WM need a compositor (picom, or the WM's own).

### Openbox + picom at `Xft.dpi: 120`: 29/29 — [`openbox-dpi120/`](../verification/phase2/x11/openbox-dpi120/)

- [`01-reading.png`](../verification/phase2/x11/openbox-dpi120/01-reading.png): rendered at scale 1.25 (`backend.log`: `scale=1.25`): larger text; the logical panel at y 560 is at root y 700. The input shape (781,700 32×30) covers the grip's logical rect × 1.25 in whole pixels.
- [`03-arrange-dragged.png`](../verification/phase2/x11/openbox-dpi120/03-arrange-dragged.png): Arrange and the drag work in root pixels (700 → 400).

### GNOME 50.4 (Mutter 50.4, XWayland), Wayland game: 47/47 — [`gnome-foot/`](../verification/phase2/x11/gnome-foot/)

`scripts/e2e/x11-gnome.sh 272 <out> foot` in the isolated headless GNOME Shell (`scripts/gnome/session.sh`, 1920×1080, scale 1). The game is `foot --fullscreen` running `spikes/x11-overlay/scripts/fake-game.sh`, a Wayland client that logs clicks, keys and focus changes. Input goes through Mutter's own virtual devices (`scripts/gnome/input.sh`, which gained `drag`); Mutter's view through `scripts/gnome/windows.sh` (`org.gnome.Shell.Eval`); the X server's through `iwr-x11-probe`.

- [`01-reading.png`](../verification/phase2/x11/gnome-foot/01-reading.png): Reading. Detection picks X11 ("no layer-shell; using X11 through XWayland"). The window is managed (not override-redirect), 32-bit TrueColor, UTILITY, ABOVE, SKIP_TASKBAR/PAGER, `WM_HINTS` input=False. Mutter stacks it above the focused fullscreen game and keeps the focus on the game. The game shows unchanged away from the panel (4 probes) and blended under it; the panel's top edge is at the y the app reports. A click on the panel body reached the game (not the overlay), keys typed over it reached the game.
- [`02-arrange.png`](../verification/phase2/x11/gnome-foot/02-arrange.png), [`03-arrange-dragged.png`](../verification/phase2/x11/gnome-foot/03-arrange-dragged.png): Arrange, twice. Each time the input shape grows to the whole window by withdraw and re-map (`remap=true` in `backend.log`), Mutter keeps the overlay above the game, the panel takes the click and the game does not, the game keeps the focus and still gets the keys. A 10-step drag moved the panel from y 789 to 389.
- [`04-back-to-reading.png`](../verification/phase2/x11/gnome-foot/04-back-to-reading.png): back in Reading after each Arrange the shape shrinks to the grip and a click on the panel reaches the game again (`pixels.txt` records that Mutter picks the game there).
- [`05-second-game-activated.png`](../verification/phase2/x11/gnome-foot/05-second-game-activated.png): a second fullscreen window (blue) mapped and activated after the overlay: it takes the focus and covers the first game, and the overlay stays above it.
- Over every step until then the game logged no focus-out, and the overlay never had Mutter's focus (`has_focus` false in every `windows-*.json`).

### GNOME 50.4, X11 game: 47/47 — [`gnome-stimulus/`](../verification/phase2/x11/gnome-stimulus/)

The same script with `iwr-stimulus --fullscreen` started with `WAYLAND_DISPLAY` unset, an X11 client as Wine and Proton games are: the same 47 checks. [`01-reading.png`](../verification/phase2/x11/gnome-stimulus/01-reading.png) shows the translation over the stimulus's Japanese text box, [`02-arrange.png`](../verification/phase2/x11/gnome-stimulus/02-arrange.png) the Arrange handles and toolbar (the game's own counter shows the one Reading click and no Arrange click), [`05-second-game-activated.png`](../verification/phase2/x11/gnome-stimulus/05-second-game-activated.png) a second stimulus (its counter at 0) under the overlay.

### What GNOME needed: the overlay covers Mutter's work area

The first GNOME run found the overlay 32 px lower than the app drew it: Mutter keeps an undecorated managed window inside the work area, so the monitor-sized window was moved below the top bar's strut (to 0,32, its bottom 32 px off screen), with clicks and drawing offset from where the app placed them. Mutter's `constrain_titlebar_visible` and `constrain_fully_onscreen` (`src/core/constraints.c`) exempt only DESKTOP, DOCK and fullscreen windows. On Mutter the backend now cuts each monitor to its work area (`_GTK_WORKAREAS_D0`, else `_NET_WORKAREA`; `x11/geometry.rs::usable`, unit-tested) and tells the app that is the output; it follows changes of those properties. Both GNOME runs check the window is at the work area (0,32 1920×1048), Mutter left it there, and the app's output equals it. The overlay cannot cover the top bar's strip, also when a fullscreen game hides the bar.

Tried and dropped: `_NET_WM_WINDOW_TYPE_DOCK`, which Mutter lets cover the strip and keeps in its TOP layer with ABOVE. On GNOME 50.4, once the DOCK overlay had been clicked (or, in one run, after Arrange alone), the game received no more clicks anywhere on screen, although Mutter's pick under the pointer was the game; no X pointer grab was held. UTILITY never showed this in any run.

### `iwannaread run` on X11 reading a game window: 27/27 — [`run-window/`](../verification/phase2/x11/run-window/)

`IWR_MODELS_DIR=… nix develop -c scripts/e2e/x11-run.sh 272 <out>` (load average 50 → 48, `loadavg.txt`): Openbox + picom, `iwr-stimulus --fullscreen --script` playing three lines (Space shows the next), `iwannaread run --window iwr-game --translator opus-mt --tm off` with hotkeys on, real OCR (PP-OCRv6) and OPUS-MT. Checks in [`checks.txt`](../verification/phase2/x11/run-window/checks.txt).

- [`00-game-alone.png`](../verification/phase2/x11/run-window/00-game-alone.png): the game before the app starts.
- [`01-subtitle.png`](../verification/phase2/x11/run-window/01-subtitle.png): the app chose X11 window capture of the game by itself (`capture_started`: backend `x11`, source `window`, `excludes_overlays` true, title `iwr-game` in `pipeline.jsonl`), read 今日は雨が降っています exactly, and the subtitle bar shows "葵 It's raining today."
- [`02-hotkey-arrange.png`](../verification/phase2/x11/run-window/02-hotkey-arrange.png): the app picked the XGrabKey provider (no portal on this bus) and bound toggle-arrange to Alt+Shift+A (`hotkeys.log`); `xdotool key alt+shift+a` entered Arrange (handles and toolbar), the same key again went back to Reading. The game never got the `a` (its log has only the Alt and Shift presses) and kept the focus.
- [`03-in-place.png`](../verification/phase2/x11/run-window/03-in-place.png): `ctl area 64 560 1152 200 in-place` (the dialogue box): the English is drawn over the Japanese line (RMSE 0.27 against 00 over the line, `pixels.txt`).
- [`04-paused.png`](../verification/phase2/x11/run-window/04-paused.png): `ctl pause`, then Space: the game shows line 2 under the overlay's backdrop, but for 8 s nothing was read or translated (`paused-events.txt`: only `paused`), and the overlay still shows line 1's English. This is the screen at the moment reading resumed.
- [`05-resumed.png`](../verification/phase2/x11/run-window/05-resumed.png): `ctl resume`: the first OCR after it read 駅前の本屋に寄りたい exactly, the game's Japanese, while the screen there showed line 1's English (04); "I need to stop by the bookstore outside Akira Station." replaced it. No OCR result in the run holds Latin text (`ocr-lines.jsonl`): window capture never sees the overlay.
- [`06-novel.png`](../verification/phase2/x11/run-window/06-novel.png): a second run on `iwr-novel --fullscreen --autoplay` (the mini game) in the default subtitle mode: four lines translated (`novel-translations.txt`), the translation drawn above the box, and no OCR line holds any translation's first 12 characters (`novel-ocr-lines.jsonl`; the box's own English quick-menu labels are read, as they are the game's).
- There is no pause hotkey in the app (the actions are toggle-arrange and snapshot); pause is the tray's or `ctl pause`.

### `iwannaread run` on X11 with a capture card's frames: 6/6 — [`run/`](../verification/phase2/x11/run/)

`IWR_MODELS_DIR=… scripts/e2e/x11-overlay.sh 270 <out> run`: the Openbox + picom session, with `iwannaread run --capture card:frames:DIR --translator opus-mt` reading two visual-novel screens of the card simulator (`iwr-hdmi-sim --png-out`, 90 frames each, looping), real OCR (PP-OCRv6) and OPUS-MT.

- [`10-run-translation.png`](../verification/phase2/x11/run/10-run-translation.png): the mirror panel (the card's picture at 0.8 scale; the black around it is the bare X root, no desktop) with the first line translated in place: "Nice, but I want to stop at the bookstore in front of the station before that."
- [`11-run-next-line.png`](../verification/phase2/x11/run/11-run-next-line.png): the next screen's translation replaced it: "Are you buying comic books again? You won't be on the shelf again." The overlay is ARGB and topmost; no panic. `pipeline.jsonl` is the pipeline's log. The debug build decoded about 3 frames a second on the loaded machine, so each screen lasted about 30 s.

## The Openbox drag failure at load 140 was the load

With 31833208 the Openbox run failed "Arrange: a drag moves the panel up" twice (y 600 → 600) at load average 138. The overlay's log of that run (`drag-ab/load140-fail-overlay.jsonl`) shows why: Arrange ends by itself after 6 s without input (`ARRANGE_IDLE`, `crates/app/src/overlay.rs`), and the click on the panel was followed 7.2 s later by `arrange_idle_exit`, before the drag's press: the screenshot between the two took that long. The drag landed in Reading and went to the game.

The A/B ([`drag-ab/`](../verification/phase2/x11/drag-ab/)): both builds (69aa9421, before the work-area cut, and 31833208), alternately, four runs each at load average 65–73: the drag passed 8 of 8, with 3.5–5.4 s from the click to the drag's press (`gaps.txt`). The work-area cut is inert there anyway: it only applies to managed windows on Mutter. Two of the eight runs (one of each build) failed two other checks for another load race: the game's fullscreen resize and first focus came after the script's fixed 1 s wait (a black reference screenshot and the start-up focus change counted as a loss).

The script now waits on states instead: the game is ready when its window is 1280 wide, it logged its focus and the screen shows its picture; before the drag it re-enters Arrange if it ended, and it polls for the panel to move. Re-run with the fix: 29/29 (load 40 → 38).

## Regression

Re-runs of this milestone, each with its load average ([`rerun-m4/summary-with-loadavg.txt`](../verification/phase2/x11/rerun-m4/summary-with-loadavg.txt)):

| Run | Result |
|---|---|
| `x11-overlay.sh 271` (Openbox, evidence refreshed in [`openbox/`](../verification/phase2/x11/openbox/)) | 29/29 |
| `x11-overlay.sh 271 <out> run` (card frames) | 6/6 ([`rerun-m4/openbox-run-checks.txt`](../verification/phase2/x11/rerun-m4/openbox-run-checks.txt)) |
| `x11-gnome.sh 273 <out> foot` on GNOME Shell 50.4 / Mutter 50.4 | 47/47 ([`rerun-m4/gnome-foot-checks.txt`](../verification/phase2/x11/rerun-m4/gnome-foot-checks.txt)) |
| `x11-gnome.sh 273 <out> stimulus` | 47/47 ([`rerun-m4/gnome-stimulus-checks.txt`](../verification/phase2/x11/rerun-m4/gnome-stimulus-checks.txt)) |
| `scripts/e2e/shell.sh 275` (Wayland: tray on headless sway, pause, settings) | 29/29 ([`wayland-regression/shell-checks.txt`](../verification/phase2/x11/wayland-regression/shell-checks.txt)) |
| `scripts/e2e/area.sh sway 270` (Wayland area mode) | 55/55 ([`wayland-regression/area-sway-checks.txt`](../verification/phase2/x11/wayland-regression/area-sway-checks.txt)) |

The images of the GNOME and card-frame runs committed earlier stand; these re-runs add their checks. The workspace gates (build, fmt, clippy `-D warnings`, `cargo test --workspace` with the models, `cargo deny check`) are in [`gates.txt`](../verification/phase2/x11/gates.txt). The vendored crate's own unit tests (including `x11/geometry.rs`) do not build: the vendored copy has no dev-dependencies (`iced`, `tempfile`).

## Not done yet on X11

Done since, in [`x11-settings.md`](x11-settings.md): the settings sheet takes the keyboard on demand and hands it back; keys type text; the clipboard; cursor shapes; per-monitor DPI through RandR (with `Xft.dpi` winning when set); reading back where a window manager put a window; the GPU probe on an X window (unit-tested, no NVIDIA run). Still open:

- Compositor **blur** (the Wayland blur protocols have no X11 counterpart wired up; the app falls back to its own frame blur, `blur: frame` in `ctl status`, not checked visually on X11), **IME** and compose.
- **The NVIDIA GPU probe on real hardware:** only Mesa software rendering on Xvfb ran it.
- **GNOME's top-bar strip:** on Mutter the overlay covers the work area only, so it cannot draw in the 32 px of the top bar, also when a fullscreen game hides the bar. DOCK would reach it but broke pointer delivery to the game.
- Other GNOME releases (48, 49, 51) and fractional scales on GNOME with this backend; real compositing managers other than picom (KWin X11, Mutter X11), real GPUs and GL/Vulkan games; several real monitors (only RandR monitors on one Xvfb screen ran).
