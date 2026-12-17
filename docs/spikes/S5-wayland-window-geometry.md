# Spike S5: Wayland window geometry

Date: 2026-10-08. Phase 0, item "S5 · Wayland window geometry" in [`ROADMAP.md`](../../ROADMAP.md).

**Question.** Wayland never tells a client where another client's window is. Yet "Follow the game window" and "Cover the source text" need the game window's on-screen rectangle. Which sources give it, on which compositors, and how exactly?

**Answer.** Every compositor tested has at least two sources that are exact to the pixel:
- **Fullscreen** works everywhere.
- **XWayland root coordinates** work for X11 (Wine/Proton) games on COSMIC, KWin and sway. They do not work on niri, where xwayland-satellite puts every window at 0,0.
- **Compositor IPC** works on all four for Wayland and X11 games. On niri it only covers floating windows.
- **Image search** (normalised cross-correlation of the window frame inside the monitor frame) works everywhere, takes about 20–70 ms per search, and still finds the window with the overlay on top of it.
- **Hyprland 0.56**, nested in a headless labwc: every source is exact, including `hyprctl clients -j` and XWayland root coordinates.

The S5 exit criterion is "Follow and Cover modes stay aligned with a fullscreen game on every layer-shell compositor, and with a windowed Wine/Proton game on at least KDE and COSMIC".
- **Met:** COSMIC, KDE, sway, niri and Hyprland.

## How alignment is proven

- **The game.** [`wl-game`](../../spikes/geometry/src/bin/wl-game.rs) is a Wayland game and [`x11-game`](../../spikes/geometry/src/bin/x11-game.rs) is an X11 game, the stand-in for Wine/Proton. Both draw the same scene: a textured background and a dialogue box at the fixed window offset **(40, 340), size 720x120**, with a **2 px yellow border**.
- **The probe overlay.** [`probe-overlay`](../../spikes/geometry/src/bin/probe-overlay.rs) is about 150 lines of smithay-client-toolkit with an shm buffer. It is one full-output, transparent, click-through layer-shell surface on the `overlay` layer. It draws a **2 px magenta outline** at the rectangle the geometry source predicts: window origin + (40, 340).
- **The pixel check.** [`check-outline`](../../spikes/geometry/src/bin/check-outline.rs) runs on a screenshot of the nested session. It passes only when all four hold:
  1. All 3 344 pixels of the outline ring are magenta.
  2. **No yellow pixel is visible anywhere.** A 1 px error leaves a yellow line next to the magenta.
  3. The pixel just inside the ring is the box's navy.
  4. The pixel just outside is neither magenta nor yellow.
- **Evidence per test:**
  - `<tag>.json` holds the source's raw data, the predicted rectangle and the check result.
  - `<tag>-zoom.png` is the box's top-left corner at 8x.
  - `<tag>-crop.png` shows the box at 1:1.
  - `<tag>-thumb.png` is the whole screen, downscaled.
- **The negative control.** The probe is placed 1 px to the right of the box. On every compositor the check **fails**, with 236 yellow pixels showing, so the check catches a 1 px error:

| Negative control (1 px off): fails | A passing test |
|---|---|
| ![negative](../verification/phase0/geometry/00-negative-control-cosmic-zoom.png) | ![pass](../verification/phase0/geometry/02-xwayland-cosmic-zoom.png) |

All tests run in isolated nested sessions:
- cosmic-comp 1.9.0, niri 26.04 and KWin 6.7.5 nested on Xvfb;
- sway 1.12 headless on the GPU.
- Hyprland 0.56.2 nested in a headless labwc 0.20.2 on the GPU, with its XWayland (`IWR_HYPR_XWAYLAND=1 scripts/nested/session.sh start hyprland`; how and why in [overlay-layer-shell.md](overlay-layer-shell.md#hyprland)).

Each runs at 1280x800, scale 1, with one output at 0,0. On a single output at the origin, output-local and global coordinates are the same.

## Results matrix

Each "works" cell links the corner zoom (the visual proof) and the JSON (data plus assertions). The full table is in [`results.json`](../verification/phase0/geometry/results.json), and Hyprland's in [`hyprland-results.json`](../verification/phase0/geometry/hyprland-results.json).

| Source | COSMIC (cosmic-comp 1.9.0) | KWin 6.7.5 | sway 1.12 | niri 26.04 | Hyprland 0.56.2 |
|---|---|---|---|---|---|
| **1. Fullscreen: window = output** (Wayland game) | works [zoom](../verification/phase0/geometry/01-fullscreen-wl-cosmic-zoom.png) · [json](../verification/phase0/geometry/01-fullscreen-wl-cosmic.json) | works [zoom](../verification/phase0/geometry/01-fullscreen-wl-kwin-zoom.png) · [json](../verification/phase0/geometry/01-fullscreen-wl-kwin.json) | works [zoom](../verification/phase0/geometry/01-fullscreen-wl-sway-zoom.png) · [json](../verification/phase0/geometry/01-fullscreen-wl-sway.json) | works [zoom](../verification/phase0/geometry/01-fullscreen-wl-niri-zoom.png) · [json](../verification/phase0/geometry/01-fullscreen-wl-niri.json) | works [zoom](../verification/phase0/geometry/hyprland-01-fullscreen-wl-zoom.png) · [json](../verification/phase0/geometry/hyprland-01-fullscreen-wl.json) ¹ |
| **1. Fullscreen** (X11 game) | works [zoom](../verification/phase0/geometry/01-fullscreen-x11-cosmic-zoom.png) · [json](../verification/phase0/geometry/01-fullscreen-x11-cosmic.json) | works [zoom](../verification/phase0/geometry/01-fullscreen-x11-kwin-zoom.png) · [json](../verification/phase0/geometry/01-fullscreen-x11-kwin.json) | works [zoom](../verification/phase0/geometry/01-fullscreen-x11-sway-zoom.png) · [json](../verification/phase0/geometry/01-fullscreen-x11-sway.json) | works ² [zoom](../verification/phase0/geometry/01-fullscreen-x11-niri-zoom.png) · [json](../verification/phase0/geometry/01-fullscreen-x11-niri.json) | works [zoom](../verification/phase0/geometry/hyprland-01-fullscreen-x11-zoom.png) · [json](../verification/phase0/geometry/hyprland-01-fullscreen-x11.json) ¹ |
| **2. XWayland root coordinates** (X11 game, windowed) | works [zoom](../verification/phase0/geometry/02-xwayland-cosmic-zoom.png) · [json](../verification/phase0/geometry/02-xwayland-cosmic.json) | works [zoom](../verification/phase0/geometry/02-xwayland-kwin-zoom.png) · [json](../verification/phase0/geometry/02-xwayland-kwin.json) | works [zoom](../verification/phase0/geometry/02-xwayland-sway-zoom.png) · [json](../verification/phase0/geometry/02-xwayland-sway.json) | **doesn't**: always 0,0 [thumb](../verification/phase0/geometry/02-xwayland-niri-thumb.png) · [json](../verification/phase0/geometry/02-xwayland-niri.json) | works [zoom](../verification/phase0/geometry/hyprland-02-xwayland-zoom.png) · [json](../verification/phase0/geometry/hyprland-02-xwayland.json) ¹ |
| **3. Compositor IPC** (Wayland game) | works: `zcosmic_toplevel_info_v1` geometry minus title bar [zoom](../verification/phase0/geometry/03-ipc-wl-cosmic-zoom.png) · [json](../verification/phase0/geometry/03-ipc-wl-cosmic.json) | works: KWin script over D-Bus [zoom](../verification/phase0/geometry/03-ipc-wl-kwin-zoom.png) · [json](../verification/phase0/geometry/03-ipc-wl-kwin.json) | works: `get_tree` [zoom](../verification/phase0/geometry/03-ipc-wl-sway-zoom.png) · [json](../verification/phase0/geometry/03-ipc-wl-sway.json) | **floating windows only**: `niri msg windows` [zoom](../verification/phase0/geometry/03-ipc-wl-niri-zoom.png) · [json](../verification/phase0/geometry/03-ipc-wl-niri.json) | works: `hyprctl clients -j` `at` [zoom](../verification/phase0/geometry/hyprland-03-ipc-wl-zoom.png) · [json](../verification/phase0/geometry/hyprland-03-ipc-wl.json) ¹ |
| **3. Compositor IPC** (X11 game) | works [zoom](../verification/phase0/geometry/03-ipc-x11-cosmic-zoom.png) · [json](../verification/phase0/geometry/03-ipc-x11-cosmic.json) | works [zoom](../verification/phase0/geometry/03-ipc-x11-kwin-zoom.png) · [json](../verification/phase0/geometry/03-ipc-x11-kwin.json) | works [zoom](../verification/phase0/geometry/03-ipc-x11-sway-zoom.png) · [json](../verification/phase0/geometry/03-ipc-x11-sway.json) | floating only [zoom](../verification/phase0/geometry/03-ipc-x11-niri-zoom.png) · [json](../verification/phase0/geometry/03-ipc-x11-niri.json) | works [zoom](../verification/phase0/geometry/hyprland-03-ipc-x11-zoom.png) · [json](../verification/phase0/geometry/hyprland-03-ipc-x11.json) ¹ |
| **Follow: move the window, read again** (Wayland game, IPC) | works [zoom](../verification/phase0/geometry/05-follow-wl-cosmic-zoom.png) · [json](../verification/phase0/geometry/05-follow-wl-cosmic.json) | works [zoom](../verification/phase0/geometry/05-follow-wl-kwin-zoom.png) · [json](../verification/phase0/geometry/05-follow-wl-kwin.json) | works [zoom](../verification/phase0/geometry/05-follow-wl-sway-zoom.png) · [json](../verification/phase0/geometry/05-follow-wl-sway.json) | works [zoom](../verification/phase0/geometry/05-follow-wl-niri-zoom.png) · [json](../verification/phase0/geometry/05-follow-wl-niri.json) | works [zoom](../verification/phase0/geometry/hyprland-05-follow-wl-zoom.png) · [json](../verification/phase0/geometry/hyprland-05-follow-wl.json) ¹ |
| **Follow** (X11 game, XWayland coordinates) | works [zoom](../verification/phase0/geometry/05-follow-x11-cosmic-zoom.png) · [json](../verification/phase0/geometry/05-follow-x11-cosmic.json) | works [zoom](../verification/phase0/geometry/05-follow-x11-kwin-zoom.png) · [json](../verification/phase0/geometry/05-follow-x11-kwin.json) | works [zoom](../verification/phase0/geometry/05-follow-x11-sway-zoom.png) · [json](../verification/phase0/geometry/05-follow-x11-sway.json) | n/a (source 2 fails) | works [zoom](../verification/phase0/geometry/hyprland-05-follow-x11-zoom.png) · [json](../verification/phase0/geometry/hyprland-05-follow-x11.json) ¹ |
| **4. Image search** (NCC, window frame inside monitor frame) | works [zoom](../verification/phase0/geometry/04-locate-cosmic-zoom.png) · [json](../verification/phase0/geometry/04-locate-cosmic.json) | works ³ [zoom](../verification/phase0/geometry/04-locate-kwin-zoom.png) · [json](../verification/phase0/geometry/04-locate-kwin.json) | works [zoom](../verification/phase0/geometry/04-locate-sway-zoom.png) · [json](../verification/phase0/geometry/04-locate-sway.json) | works ³ [zoom](../verification/phase0/geometry/04-locate-niri-zoom.png) · [json](../verification/phase0/geometry/04-locate-niri.json) | works [zoom](../verification/phase0/geometry/hyprland-04-locate-zoom.png) · [json](../verification/phase0/geometry/hyprland-04-locate.json) ¹ |
| **5. Manual placement** | always available (the floor) | ← | ← | ← | ← |

Notes on the table:
- ¹ **Hyprland 0.56.2 ran nested in a headless labwc 0.20.2** ([how](overlay-layer-shell.md#hyprland)). It aborts nested in every other harness host, which offer `xdg_wm_base` v5 (sway 1.12, weston 16) or no `zwp_linux_dmabuf_v1` v4 (niri, KWin, COSMIC) ([earlier attempts](../verification/phase0/geometry/hyprland-nested.txt)).
  - Its evidence files carry a `hyprland-` prefix.
  - A window rule floats the games, so they keep 800x500. Hyprland centred the Wayland game at 240,150 and honoured the X11 game's requested 300,200.
  - The negative control fails there too, with the same 236 yellow pixels ([zoom](../verification/phase0/geometry/hyprland-00-negative-control-zoom.png) · [json](../verification/phase0/geometry/hyprland-00-negative-control.json)).
- ² **xwayland-satellite drops early fullscreen requests.** It ignored a `_NET_WM_STATE_FULLSCREEN` property set before mapping, and a client message sent right after `MapWindow`. A second client message after the first `Expose` worked. Whether real Wine games ask early enough to hit this still needs a test with Wine. Either way, fullscreen detection must check sizes, not assume them.
- ³ **No toplevel capture on KWin and niri.** Neither offers toplevel capture to normal clients, so the "window frame" there is the game's own first buffer (`wl-game --dump`). It stands in for what a portal WINDOW stream would deliver. COSMIC, sway and Hyprland used real ext-image-copy-capture window frames.

## Per-source findings

### 1. Fullscreen

When the game is fullscreen on an output, the window rectangle is that output's rectangle. This held for Wayland and X11 games on all four compositors.

The overlay must confirm "fullscreen" rather than assume it, using any one of:
- the window capture's size equals the output size;
- the IPC fullscreen state (sway `fullscreen_mode`, KWin `fullScreen`, the COSMIC `state` event);
- for X11 games, window size = root size at root 0,0.

### 2. XWayland geometry (Wine/Proton games)

[`x11-geom`](../../spikes/geometry/src/bin/x11-geom.rs) finds the window by name with x11rb and calls `TranslateCoordinates(win, root, 0, 0)`. This took 56–175 µs.
- **Hyprland: exact** too. It honoured the requested position (300,200), and `hl.dsp.window.move` moves showed up in the next `TranslateCoordinates`.
- **COSMIC, KWin and sway: exact.** Rootless XWayland's root space is the compositor's global logical space at scale 1, and the result is the client-area origin: no title bar to subtract.
  - KWin honoured the game's requested position (300,200 for the frame, so the client area is at 300,236).
  - COSMIC centred the window instead.
  - sway tiled it.
- **The X11 source updates on moves.** In the Follow tests the window was moved by a title-bar drag on COSMIC, a KWin script and `swaymsg move position`. The next `TranslateCoordinates` returned the new origin, and the probe matched it. A real overlay would subscribe to `ConfigureNotify` instead of polling.
- **niri: wrong.** xwayland-satellite maps every X11 window at root 0,0, whatever its real position. In the test the window was really at 16,16, and the probe missed the box ([thumb](../verification/phase0/geometry/02-xwayland-niri-thumb.png)).
  - Recognise satellite by the EWMH window-manager name, which is root `_NET_SUPPORTING_WM_CHECK` → `_NET_WM_NAME` ([x11-wm-names.jsonl](../verification/phase0/geometry/x11-wm-names.jsonl)). The values are "Smithay X WM" (COSMIC), "KWin", "wlroots wm" (sway) and "xwayland-satellite" (niri). Hyprland's is "Hyprland :D" (from `x11-geom` in [its json](../verification/phase0/geometry/hyprland-02-xwayland.json)).
  - Satellite stores `_NET_WM_NAME` as `STRING`, not `UTF8_STRING`, so read it with `AnyPropertyType`.
- **Not tested: XWayland scaling.** With HiDPI and fractional scale, KWin's and COSMIC's XWayland scaling options make root coordinates physical pixels while the overlay works in logical ones. Test before relying on this source at scale ≠ 1.

### 3. Compositor IPC

- **sway: works.** Use `swaymsg -t get_tree`. The content origin is `rect.{x,y} + window_rect.{x,y}`: `rect` is the container including border and title bar, and `window_rect` is relative to it. This works for tiled and floating windows, and for Wayland and X11 windows alike (`shell: "xdg_shell"` / `"xwayland"`). A query takes about 3 ms including process start. Not tested: `swaymsg -t subscribe '["window"]'` for push updates.
- **KWin: works.** [`kwin-geom`](../../spikes/geometry/src/bin/kwin-geom.rs) uses the same approach as kdotool:
  1. Load a one-shot script with `org.kde.kwin.Scripting.loadScript` and run it through `/Scripting/Script<id>`.
  2. The script returns `clientGeometry` (the content), `frameGeometry` and `bufferGeometry` through `callDBus()` to a tiny zbus service.

  A round trip takes 3–4 ms. KWin has no direct "list windows" D-Bus call. A long-lived script could instead connect to `frameGeometryChanged` and push updates (not tested). The same script API moves windows, which is how the Follow test moved them.
- **COSMIC: works, after subtracting the title bar.** Use `zcosmic_toplevel_info_v1` v3 through `ext_foreign_toplevel_list_v1` and `get_cosmic_toplevel`. Upstream cosmic-comp 1.9.0 behaves as follows (`src/wayland/protocols/toplevel_info.rs:540-622`):
  - **What it sends:** `zcosmic_toplevel_handle_v1.geometry(output, x, y, w, h)`, once per output on creation and again whenever the geometry changes.
  - **Coordinates:** output-local.
  - **Title bar:** included. `set_geometry` adds the server-side header height (`src/shell/element/surface.rs:293-297`). Here that is 36 px: the event says 800x536 for an 800x500 window.
  - **During a resize:** nothing is sent until the resize ends.
  - **Content origin:** COSMIC's toplevel capture is content-only (800x500), so content = `(x, y + h − capture_h)`. The probe confirmed this for Wayland and X11 games.
  - **Timing:** the first geometry event arrives about 100 ms after `get_cosmic_toplevel`, from the compositor's refresh loop, not within the next roundtrip.
  - **During a move:** a 0.6 s title-bar drag produced no geometry event during the drag and one at the drop ([event log](../verification/phase0/geometry/05-follow-cosmic-geometry-events.jsonl)). Follow mode on COSMIC therefore jumps at the end of a move.
  - **Access:** the global is visible to ordinary clients when no security context (sandbox) is involved. A Flatpak build may not see it; that belongs to spike S4.
- **niri: floating windows only.** `niri msg --json windows` gives a `layout` for each window.
  - **Tiled windows:** only `pos_in_scrolling_layout` (column and index), `tile_size` and `window_size`. **`tile_pos_in_workspace_view` is `null`**, and the view's scroll offset is not exposed, so a tiled window's screen position cannot be computed.
  - **Floating windows:** `tile_pos_in_workspace_view + window_offset_in_tile` was exact, for Wayland and X11 windows (the IPC sees satellite's X11 windows correctly), and it followed `move-floating-window`.
  - **Not tested:** `niri msg event-stream` for push updates. The niri query timings in the JSON include a `nix build` path lookup in the test script and are not meaningful.
- **Hyprland: works.** `hyprctl clients -j` gives `at` and `size`, the window's goal rectangle: `w->position()`/`size(GEOMETRIC_GOAL)` in `src/debug/HyprCtl.cpp:394-427`.
  - **Content origin:** `at` is the content origin, because Hyprland draws its border outside it.
  - **Exact for:** Wayland and X11 (`"xwayland": true`) floating windows, before and after `hyprctl dispatch 'hl.dsp.window.move({ x = 150, y = 120, window = "title:^iwr-game$" })'`.
  - **Lua config:** with one, `hyprctl dispatch` takes Lua (`hl.dispatch(...)`).
  - **Speed:** a query takes 10–12 ms (two runs), including process start.
  - **Not tested:** tiled windows, and push updates through Hyprland's event socket. That socket's path is one byte too long under the harness's runtime dir.

### 4. Image search

[`locate`](../../spikes/geometry/src/bin/locate.rs) finds the window frame inside the monitor frame by normalised cross-correlation on a grayscale pyramid:
1. An exhaustive search at 1/8 scale.
2. Refinement at 1/2 scale within ±4 px.
3. Refinement at full scale within ±2 px.

It runs on one thread with no SIMD work.

| | Found at (truth) | NCC | Median time (15 runs, 1280x800 monitor) | With a 360x160 magenta box over the window |
|---|---|---|---|---|
| COSMIC (800x500 window frame from toplevel capture) | 240,136 (correct) | 0.996 | 20 ms | 240,136, NCC 0.83 |
| KWin (800x500 game buffer) | 240,168 (correct) | 1.000 | 49 ms | 240,168, NCC 0.93 |
| sway (1276x773 toplevel capture) | 2,25 (correct) | 1.000 | 17 ms | 2,25, NCC 0.90 |
| niri (800x768 game buffer) | 16,16 (correct) | 1.000 | 73 ms | 16,16, NCC 0.88 |
| Hyprland (800x500 window frame from toplevel capture) | 240,150 (correct) | 1.000 | 18 ms (19 ms in an earlier run) | 240,150, NCC 0.90 |

- **Accuracy:** pixel-exact on every compositor; each probe check passed. COSMIC scores 0.996 because its rounded window corners differ from the square capture.
- **Robustness:** it found the right position with the overlay covering part of the window.
- **Cost:** most of the time goes to the full-resolution refinement with the whole template. Refining on a central crop, or with SIMD, would cut it a lot.
- **Use:**
  - As the universal fallback, wherever both a window frame and a monitor frame exist. On portal-only compositors that means a persisted monitor stream plus the window stream.
  - At a low rate, or when the window frame's size changes.
  - To verify the other sources.
- **Not tested here:** scaled windows, windows partly off-screen, two identical windows, and fast-moving game content between the two captures.

## Recommended strategy order

> **2026-12-02:** the implemented order differs. The compositor IPC comes first (only it knows its own fullscreen state, and a game windowed at desktop resolution has the output's size), XWayland second with X pixels converted to logical, and fullscreen-by-size only checks the answer: [`docs/phase2/geometry.md`](../phase2/geometry.md), agent-notes/capture.md "Window geometry".

For each game window, the overlay tries these in order and keeps the first that applies. It re-checks on resize, on fullscreen changes and when capture frames change size.

1. **Fullscreen.** If the game is fullscreen (checked by size, not assumed), the window rectangle is the output rectangle. This is exact on every compositor and costs nothing.
2. **XWayland root coordinates**, for X11 (Wine/Proton) games, unless the X window manager is `xwayland-satellite`. Updates come by `ConfigureNotify`. Exact on COSMIC, KWin and sway.
3. **Compositor IPC**, for Wayland-native games, and for X11 games under satellite:
   - sway / wlroots-IPC: `get_tree`.
   - KWin: a script over D-Bus.
   - COSMIC: `zcosmic_toplevel_info_v1` geometry minus the title bar, sized from the capture.
   - niri: `niri msg windows`, floating windows only.
   - Hyprland: `hyprctl clients -j` (`at`). Verified nested, not on real hardware.
4. **Image search** of the window frame inside a low-rate monitor frame. Use it for tiled niri windows, for GNOME and other compositors without IPC, and as a cross-check.
5. **Manual placement** in Arrange mode, re-done when the window moves.

Per desktop:

| Desktop | Fullscreen | Windowed X11 game | Windowed Wayland game |
|---|---|---|---|
| KDE Plasma | 1 | 2, then 3 (KWin script), then 4 | 3, then 4 |
| COSMIC | 1 | 2, then 3 (toplevel info), then 4 | 3, then 4 |
| sway and other wlroots | 1 | 2, then 3 (`get_tree`), then 4 | 3, then 4 |
| niri | 1 | 3 if floating, else 4 (never 2) | 3 if floating, else 4 |
| Hyprland | 1 | 2, then 3 (`hyprctl`), then 4 | 3, then 4 |
| GNOME (not tested here) | 1 | 2 likely (Mutter's XWayland is rootless), then 4 | 4 |

## Not covered

- Fractional scaling and HiDPI (scale ≠ 1), multiple outputs (non-zero output offsets) and rotated outputs.
- GNOME (spike S1 covers GNOME).
- Real DRM sessions: all tests here are nested or headless.
- Push-update latency for sway, niri, KWin and Hyprland events, and XWayland `ConfigureNotify`. Only COSMIC's events were observed.
- Real Wine/Proton games: `x11-game` is a plain x11rb window. Its size hints ask for its own position.

## Harness notes (what the spike had to work around)

- **No XWayland in the sandbox.** `/tmp/.X11-unix` is read-only, so every compositor disables XWayland silently. [`session-xw.sh`](../../spikes/geometry/scripts/session-xw.sh) works around it:
  - It runs a copy of `scripts/nested/session.sh` inside `bwrap --dev-bind / / --tmpfs /tmp/.X11-unix`.
  - It puts `Xwayland` and `xwayland-satellite` on `PATH`.
  - It adds `--xwayland` to KWin's command line.
  - It reserves `:0` by writing `/tmp/.X0-lock` with PID 1. Otherwise the nested XWayland takes `:0`, which shadows the live `DISPLAY=:0` for every sandboxed process.
  - It finds the display from the `/tmp/.X<N>-lock` whose PID carries the session's runtime dir.
- **x11rb's own transport can't reach the sockets.** Clients outside the bwrap mount namespace only reach the X socket through its abstract address. x11rb's pure-Rust transport ignores abstract sockets, so the spike uses `XCBConnection` (libxcb).
- **Nested KWin locks itself.** After 5 idle minutes it auto-locks, and without logind it then shows "The screen locker is broken" over everything. `session-xw.sh` writes `kscreenlockerrc` with `Autolock=false` first.
- **sway's lazy XWayland can miss a window.** sway starts XWayland lazily and stops it with its last client. A window created while the restarted XWayland's window manager is still coming up was never managed, which happened twice. `run.sh` keeps one idle X connection (`xdotool sleep`) open during X11 tests.
- **The pointer sprite can cover the probe.** It shows in screenshots and once covered 8 outline pixels. `run.sh` parks the pointer at the corner before each screenshot.

## Reproduce

```sh
nix develop -c bash -c 'cargo build --release --manifest-path spikes/geometry/Cargo.toml &&
  cargo build --release --manifest-path spikes/capture/Cargo.toml &&
  spikes/geometry/scripts/run-all.sh'            # ~10 min; displays 120-123; writes results.json
nix develop -c spikes/geometry/scripts/wm-names.sh   # X window-manager names per compositor
# One source on one session:
nix develop -c spikes/geometry/scripts/session-xw.sh kwin 121 .cache/s5/kwin
nix develop -c spikes/geometry/scripts/run.sh .cache/s5/kwin ipc-wl
nix develop -c scripts/nested/session.sh stop .cache/s5/kwin
# Hyprland, nested in a headless labwc (display 154; writes hyprland-*, hyprland-results.json):
nix develop -c spikes/geometry/scripts/hyprland-nested.sh 154
```

All the code is in [`spikes/geometry/`](../../spikes/geometry/), a separate Cargo workspace. It does not depend on the iced crates.
