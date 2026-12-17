# Phase 1: `iwr-capture`, capture backends and window geometry

Date: 2026-10-09. ROADMAP Phase 1, "Capture backends: portal ScreenCast (ashpd + pipewire-rs) with restore tokens, plus ext-image-copy-capture; damage metadata wired through".

**What this delivers.** The `iwr-capture` crate (`crates/capture`) turns the Phase 0 capture and S5 spikes into product code:

- **`ExtImageCopyCapture`** captures a window or an output through `ext-image-copy-capture-v1`, with `ext-foreign-toplevel-list-v1` handles. It needs no dialog and never sees the overlay. COSMIC, sway and Hyprland offer it.
- **`PortalCapture`** uses the xdg-desktop-portal ScreenCast through ashpd, with types WINDOW|MONITOR and `persist_mode=2`. Frames come from PipeWire through pipewire-rs. Restore tokens live in an injectable `RestoreTokenStore` and are saved after every `Start`. `SPA_META_VideoDamage`, `VideoCrop` and `Header` are read.
- **`geometry`** provides a `GeometryProvider` trait, seven providers (fullscreen, XWayland, COSMIC toplevel info, sway IPC, KWin script, `hyprctl`, niri IPC), NCC image search, and `detect_provider()`, which builds the S5 chain for the running compositor.
- **Every frame knows what it is and where it is on screen.** `Frame::source` says `Window` or `Output`, and `CaptureSource::excludes_overlays()` reports which. `Frame::geometry` gives the global logical rectangle the pixels cover, plus the frame-to-logical scale, so an OCR box maps to the screen with `Frame::to_logical`.

**Verdict.** Every harness test passes, on every compositor where the check can run:

- window capture on COSMIC, sway and Hyprland;
- the portal on KDE, with the picker clicked by injected input and the token reused after a portal-stack restart;
- every geometry provider on COSMIC, sway, KWin, niri and Hyprland, pixel-exact.

niri's window capture could not be streamed in the harness; the reason is in the support table below. The matrix is [`results.json`](../verification/phase1/capture/results.json).

## Which compositors give a window source

A window source is one window's own buffers. No other surface can appear in it, so the overlay is excluded by construction. That makes it a hard requirement for in-place overlays, which draw over the very text being read.

| Compositor | Window source | How | Dialog | Tested here |
|---|---|---|---|---|
| COSMIC (cosmic-comp 1.9.0) | **yes** | `ExtImageCopyCapture` (ext-image-copy-capture + foreign-toplevel source) | none | **yes**: windowed and fullscreen, overlay excluded |
| sway 1.12 (wlroots) | **yes** | `ExtImageCopyCapture` | none | **yes**: windowed and fullscreen, overlay excluded |
| Hyprland 0.56.2 | **yes** | `ExtImageCopyCapture` | none | **yes**: windowed and fullscreen, overlay excluded |
| KDE Plasma (KWin 6.7.5) | **yes** | `PortalCapture`, WINDOW source (KWin offers no ext-image-copy-capture to clients) | the picker once; the restore token skips it afterwards (across game relaunches too, per Phase 0) | **yes**: picker, token restore, overlay excluded |
| niri 26.04 | **expected, not verified** | `PortalCapture` through xdg-desktop-portal-gnome, which drives the Mutter-compatible ScreenCast D-Bus API niri serves. niri has no ext-image-copy-capture, only wlr-screencopy, which is output-only ([probe](../verification/phase1/capture/niri-window-capture-probe.txt)). | the GNOME picker | **partly**: the picker lists the game, the injected click selects it ([screenshot](../verification/phase1/capture/niri-portal-02-after-click-row.png)), and niri receives `RecordWindow` for it. Then niri fails with "no GBM device available": nested on Xvfb it renders with llvmpipe and has no render node to allocate stream buffers. A real session has one. ([log](../verification/phase1/capture/niri-portal-niri-log.txt), [result](../verification/phase1/capture/niri-portal-results.json)) |
| GNOME, COSMIC portal | yes | `PortalCapture` | the picker | in Phase 0 only, with the spike's GStreamer client ([report](../spikes/capture-without-dialogs.md)); not re-run with pipewire-rs |

The pipeline should pick `ExtImageCopyCapture` when `ext_capture_available()` holds, and `PortalCapture` otherwise; `default_backend(tokens)` does exactly that. For in-place overlays it must check `excludes_overlays()`: a portal user can still pick a monitor. Set `PortalOptions::allow_monitor = false` to offer windows only.

## API (changes to the Phase 0 draft)

`CaptureSource` stays object-safe (a unit test boxes it, and boxes a `GeometryProvider`).

- `list_windows()` now returns `Vec<WindowInfo { handle, title, app_id }>` instead of `(handle, title)` pairs. The handle is the `ext_foreign_toplevel_handle_v1` identifier.
- Two new trait methods, both with defaults:
  - `source_kind() -> Option<SourceKind>`, where `SourceKind` is `Window` or `Output`;
  - `excludes_overlays() -> bool`.
- `CaptureTarget::Picked { restore_key }` is new: the portal's picker, with the token stored under `restore_key`. The region of `CaptureTarget::WindowRegion` is now in frame pixels, which equal logical pixels at scale 1.
- `CaptureError` gains `Unsupported(String)` and `Stopped(String)`. `CaptureCapabilities` gains `lists_windows`.
- `Frame` changes:
  - Frames are always upright: the compositor's transform is undone, and the damage is transformed with them.
  - `damage` has new semantics. The first frame carries the whole frame. Empty damage means nothing changed: an idle frame. The old meaning was "empty = unknown".
  - New fields:
    - `damage_exact`: false when a PipeWire stream sends no damage metadata and the frame reports full damage;
    - `sequence`;
    - `source: SourceKind`;
    - `geometry: Option<FrameGeometry>`.
  - `timestamp` is `CLOCK_MONOTONIC`, normalised.
  - New helpers: `rgb_at`, `to_rgb8`, `crop`, `to_logical`, `damage_covers_changes`.
  - `PixelFormat` gains `Rgbx8`.
- `FrameGeometry` holds:
  - `logical`: the global logical rectangle the pixels cover. It is the decorated window when the stream includes KWin's title bar.
  - `content`: the window's content area.
  - `scale_x` and `scale_y`, `output`, `fullscreen`, `provider` and `measured_at`.
  - Methods: `frame_to_logical` and `logical_to_frame`.
- `Pacing { max_fps, idle_interval }`: changed frames come at most `max_fps` times a second, plus an idle frame every `idle_interval` (default 1 s) when nothing changes. `start(target, max_fps)` still takes `max_fps`.
- `RestoreTokenStore` (`load`, `save`) with `MemoryTokenStore` and `FileTokenStore`. `default_backend(tokens)` now takes a store.
- `clock::{monotonic_now, realtime_now, normalise}` and `Transform` (`wl_output.transform`) are public.
- Linux backends: `ExtImageCopyCapture`, `PortalCapture`, `PortalOptions`, `ExtCaptureStats`, `PortalStats`, `probe_ext_capture()` and `ext_capture_available()`.
- `geometry` module:
  - `GeometryProvider` with `window_geometry(&WindowQuery) -> Result<Option<WindowGeometry>>`, and `window_rect(&WindowQuery) -> Option<Rect>` (output-local logical);
  - `WindowGeometry`: `rect`, `decorated`, `output`, `output_rect`, `fullscreen` and `source`, with `global()` and `frame_geometry(w, h)`;
  - `ChainProvider`, `ImageSearchProvider`, `locate`, `detect_provider()`, `Compositor`;
  - the seven Linux providers, and `list_outputs()`.

## How the backends work

**ExtImageCopyCapture** (`crates/capture/src/linux/ext_capture.rs`).

- **Capture.** It uses one `wl_shm` buffer in a memfd, read with `pread`, preferring XRGB, ARGB, XBGR then ABGR. COSMIC offers 4 shm formats; sway and Hyprland offer 1–2 shm and 2 dmabuf formats. The buffer is reallocated when the session's constraints change.
- **Pacing.** The `Pacer` hides the two compositor behaviours:
  - COSMIC answers every capture request at once: in 5 s at `max_fps` 60 it answered 295 requests, 146 of them without damage. Those frames are not returned.
  - sway and Hyprland hold a request until the window changes. The backend then hands out an idle frame from the last pixels when one is due.
- **Clock.** cosmic-comp stamps every undamaged frame with `CLOCK_REALTIME`; all 146 above were. `clock::normalise` recognises the clock by its value and converts.
- **Transform.** Nested COSMIC output captures report `flipped_180`. Undoing it makes the output frame match the screenshot with 0 differing pixels ([json](../verification/phase1/capture/window-cosmic-a-output-vs-screen.json)).
- **Geometry.** Window frames get theirs from `detect_provider()`, queried at most every 250 ms and whenever the frame size changes. (2026-12-02: superseded; a background thread per capture session queries, frame delivery never waits, and the compositor IPC is asked before XWayland: [phase2/geometry.md](../phase2/geometry.md).) The capture size goes to COSMIC's provider, which subtracts the title bar with it. Output frames use the output's xdg-output rectangle.

**PortalCapture** (`crates/capture/src/linux/portal.rs`, `pw.rs`).

- **D-Bus.** All D-Bus work runs on a one-worker tokio runtime inside the crate through `run()`, which spawns the future and waits on a std channel. This works from any thread, including a `spawn_blocking` thread of the app's own runtime, where `Runtime::block_on` panics (unit test `run_works_from_inside_another_runtime`).
- **Session lifetime.**
  - zbus objects are dropped on that runtime: a `PortalSession` guard closes the session on every exit path. An earlier version dropped the session outside the runtime and panicked at `stop()`; the harness caught it.
  - If the portal closes the session before `Start` answers (niri in the harness), `start` returns `Stopped` at once instead of waiting.
- **PipeWire.** Frames come from a PipeWire thread connected to the portal's fd. It offers BGRx, BGRA, RGBx and RGBA in MemFd/MemPtr, and requests the header, damage and crop metadata.
  - A one-frame slot keeps the newest pixels and the union of the damage when the consumer is slower, so no change is lost.
  - Damage-region and crop metadata are applied when present.
- **Geometry.**
  - The portal does not say which window was picked, so `set_window_query(title / app id)` enables `Frame::geometry` for window streams.
  - `WindowGeometry::frame_geometry` chooses the decorated rectangle when it fits the frame better. KWin streams include the title bar: 800×536 for an 800×500 window.
  - Monitor streams use the portal's own position and size.

**Geometry** (`crates/capture/src/geometry/`, `linux/geometry/`).

| Provider | How |
|---|---|
| sway | i3 IPC `GET_TREE` on `$SWAYSOCK`, `rect + window_rect` |
| Hyprland | `j/clients` and `j/monitors` on its request socket, `at`/`size` |
| niri | `Windows`, `Workspaces`, `Outputs` on `$NIRI_SOCKET`; floating windows only |
| KWin | a one-shot script loaded over D-Bus; it reports `clientGeometry`, `frameGeometry` and the output through `callDBus` to our unique bus name |
| COSMIC | `zcosmic_toplevel_info_v1` geometry, generated from the vendored XML in `crates/capture/protocols/`, minus the title bar |
| XWayland | `TranslateCoordinates` through libxcb; returns `None` under xwayland-satellite |
| fullscreen | the frame size equals exactly one output's size |
| image search | the S5 NCC pyramid |

`detect_provider()` probes the sockets and globals; it does not trust `XDG_CURRENT_DESKTOP`, which a nested session may inherit from its host. It builds the chain fullscreen → XWayland → compositor IPC → image search.

## Results

All from the final run of `scripts/e2e/capture-all.sh`: 2026-10-08 22:47–23:03, the machine's load average 4–10, debug builds. Matrix: [`results.json`](../verification/phase1/capture/results.json); each test has its own `*-results.json`.
fmt, clippy (Linux, Windows MSVC, macOS), the workspace tests and `cargo deny`: [`checks.txt`](../verification/phase1/capture/checks.txt). The run log is [`capture-all-log.txt`](../verification/phase1/capture/capture-all-log.txt).

### Window capture: ext-image-copy-capture (`scripts/e2e/capture-window.sh`)

The game is `tools/stimulus`. The overlay is the real `iwannaread overlay`, with its panel over the game's dialogue box and text set through `iwannaread ctl text`.

| | COSMIC | sway | Hyprland |
|---|---|---|---|
| Window frame | 800×496, content only | 1276×773 (tiled), content only | 1276×796 (tiled), content only |
| `Frame::geometry` matches the screenshot (NCC position of the frame in a screenshot = `geometry.logical`) | [240,136] = [240,136], NCC 0.997 (COSMIC's rounded corners) | [2,25] = [2,25], NCC 1.000 | [2,2] = [2,2], NCC 1.000 |
| Overlay pixels in window frames (differing pixels against the frame before the overlay) | **0** over every frame | **0** | **0** |
| The same overlay on screen and in an output capture (panel pixels that differ from before the overlay) | 89 077 of 89 280 on screen and in the output capture | 221 344 of 221 564 | 228 218 of 228 452 |
| Static game for 3.5 s | 2 damaged frames (COSMIC sends full damage twice), then 3 idle frames, 1/s | 1 damaged, 3 idle | 1 damaged, 3 idle |
| 30 fps animated game, `max_fps` 60: frames with damage per second | 30.3 | 30.1 | 30.0 |
| Changed pixels outside the reported damage | **0** (149 frames) | **0** (151) | **0** (150) |
| Game tick → frame in hand, p50 / p95 | 12.7 / 19.7 ms | 3.4 / 4.8 ms | 4.7 / 6.0 ms |
| Presentation time → frame in hand, p50 / p95 | 1.0 / 1.9 ms | 1.8 / 3.2 ms | 2.7 / 3.9 ms |
| `max_fps` 15 cap | 15.2 fps | 15.0 fps | 14.9 fps |
| **Fullscreen game as a window source** | 1280×800, geometry `fullscreen` = output [0,0,1280,800], **0** overlay pixels with the in-place panel on top | same | same |
| Isolation audit while running | PASS | PASS | PASS |

- **Ticks.** The tick latency comes from the stimulus' tick strip (`--animate-fps 30`), decoded in every frame and matched to the game's own `CLOCK_MONOTONIC` log.
- **Why COSMIC's latency is higher.** COSMIC answers at once, so the backend polls at `max_fps`. The frame in hand is up to one poll interval old.
- **Damage size.** The stimulus (iced/wgpu) damages its whole surface on every frame, so the compositor damage is the whole window. "0 changed pixels outside damage" is true but not a test of partial damage; the Phase 0 spike showed exact 20×20 damage on COSMIC and sway with a partial-damage client.

Evidence (prefix `window-<comp>-`):

| Files | Shows |
|---|---|
| `01-window-before-overlay`, `02-screen-before-overlay`, `03-output-before-overlay` | the window frame, the screen and an output capture |
| `04-screen-with-overlay`, `05-window-with-overlay`, `06-output-with-overlay` | the overlay on screen and in the output capture, and **not** in the window frame |
| `07`/`08-anim-*` | the animated game with its tick strip |
| `09`–`11` | the fullscreen game: the window source, the screen with the in-place panel, the window frame without it |

For example: COSMIC [screen with overlay](../verification/phase1/capture/window-cosmic-04-screen-with-overlay.png) next to the [window frame](../verification/phase1/capture/window-cosmic-05-window-with-overlay.png); Hyprland's fullscreen [screen](../verification/phase1/capture/window-hyprland-10-screen-fullscreen-with-overlay.png) next to its [window frame](../verification/phase1/capture/window-hyprland-11-fullscreen-window-with-overlay.png). Per-frame logs are in `*-frames.jsonl`; the checks are in `window-<comp>-results.json`.

### Portal: KDE (`scripts/e2e/capture-portal.sh`)

`kwin_wayland --virtual` (OpenGL on renderD128), xdg-desktop-portal 1.22.1 with xdg-desktop-portal-kde 6.7.5, PipeWire and WirePlumber with hardware monitors off, all on a private bus. The probe registers the host app id `io.github.iwannaread.CaptureProbe`; the picker then shows its name.

| | run 1 (no token) | run 2 (portal stack restarted, token from run 1) |
|---|---|---|
| Picker | shown ([screenshot](../verification/phase1/capture/portal-kde-02-run1-picker.png)); one injected click on the game's card, 504 px below the dialog's top edge, picks it | **not shown**: `Start` answered in 71 ms with no input, KWin's window list held no picker, and the screen below the game's tick strip (y ≥ 200, where the dialog would be) was pixel-identical before and after `Start` |
| `Start` round trip | 2.74 s (picker + click) | **71 ms** |
| Token | issued, saved to the `FileTokenStore` | offered, and a fresh one saved |
| Source | `Window`, `excludes_overlays()` true | same |
| Stream | 800×536 BGRx MemFd (content plus KWin's title bar); damage metadata on 184 of 184 buffers, PTS on all, no crop metadata | 151 frames in 5 s |
| Frames with damage per second (game at 30 fps) | 30.7; 0 changes outside damage | 30.1 |
| Game tick → frame, p50 / p95 | 2.7 / 6.5 ms | — |
| `Frame::geometry` | `kwin-script`: logical [240,132,800,536] (decorated), content [240,168,800,500]; NCC places the frame at [240,132] in the screenshot (score 0.989; the tick strip differs) | — |
| Overlay over the game | — | visible on screen; **0** differing pixels in all 151 window frames (below the title bar and tick strip) |

- **KWin's PTS.** `SPA_META_Header.pts` lags the content: p50 23 ms at 30 fps. Use the tick latency, not the PTS, as the capture latency on KDE.
- **Evidence** (prefix `portal-kde-`):
  - the picker, frames and screenshots: `01`–`08`;
  - the client logs (`run1-client.log`, `run2-client.log`);
  - the window lists sampled during `Start` (`*-windows-during-start.jsonl`);
  - `permission-store.txt` and `frontend.log`;
  - the isolation audit (PASS) and `host-journal.txt` (none).

### Geometry (`scripts/e2e/capture-geometry.sh`)

The S5 method:

- `wl-game` and `x11-game` draw a dialogue box with a yellow border at window offset (40,340).
- The probe overlay draws a 2 px magenta outline where the provider says the box is.
- `check-outline` passes only if every ring pixel is magenta and no yellow is visible anywhere.
- A 1-px-off negative control must fail on each compositor, and it did, showing its yellow line.

Every source is `iwr-capture` itself (`iwr-capture-probe geometry`). "Known" is the content origin the compositor was told to use, through its own move command, or, after a title-bar drag, the old position plus the drag.

| Test | COSMIC | sway | KWin | niri | Hyprland |
|---|---|---|---|---|---|
| 01 fullscreen (chain → `fullscreen`) | ✓ [0,0] | ✓ [0,0] | ✓ [0,0] | ✓ [0,0] | ✓ [0,0] |
| 02 XWayland | ✓ [240,136] = known | ✓ [2,25] = known | ✓ [300,236] = known | **refuses (satellite)** ✓ | ✓ [300,200] = known |
| 03 chain on the X11 game | ✓ via `xwayland` | ✓ `xwayland` | ✓ `xwayland` | tiled: unknown ✓ | ✓ `xwayland` |
| 04 compositor IPC on the X11 game | ✓ `cosmic-toplevel-info` | ✓ `sway-ipc` | ✓ `kwin-script` | ✓ floating [130,70] = known | ✓ `hyprctl` |
| 05 compositor IPC on the Wayland game | ✓ [240,136] = known | ✓ [2,25] = known | ✓ [240,168] = known | tiled: unknown ✓; floating ✓ [130,70] = known | ✓ [240,150] = known |
| 06 chain on the Wayland game | ✓ `cosmic-toplevel-info` | ✓ `sway-ipc` | ✓ `kwin-script` | ✓ `niri-ipc` | ✓ `hyprctl` |
| 07 follow: move, read again | ✓ [150,76] = drag (−90,−60) | ✓ [152,145] = known | ✓ [150,156] = known | ✓ [300,200] = known | ✓ [150,120] = known |
| 08 image search | ✓ | ✓ | ✓ | ✓ | ✓ |
| 09 chain on a tiled niri window, with frames | | | | ✓ ends in `image-search` | |
| IPC query time, p50 | 0.85 ms | 0.19 ms | 1.04 ms | 0.09 ms | 0.15 ms |

- **Window frames for image search.** On COSMIC, sway and Hyprland the window frame is a real `ExtImageCopyCapture` frame. On KWin and niri, which have no toplevel capture, it is the game's own first buffer.
- **Image search cost.** 230–266 ms per search in this debug build. The spike measured 17–73 ms in release.
- **niri X11 window.** On niri the floating X11 window is narrower than the game's box, so the box's right end is cut off ([crop](../verification/phase1/capture/geometry-niri-04-ipc-x11-crop.png)). The top, left and bottom ring and the corner [zoom](../verification/phase1/capture/geometry-niri-04-ipc-x11-zoom.png) still pin the position.
- **Evidence:** `geometry-<comp>-NN-<test>-{zoom,crop,thumb}.png` and `.json`, `geometry-<comp>-08-window-frame.png`, `geometry-<comp>-results.json`.

## Reproduce

From the repo root:

```sh
nix develop -c cargo build --workspace
nix develop -c cargo build --release --manifest-path spikes/geometry/Cargo.toml          # games, probe overlay, pixel check
(cd spikes/capture/portal-persist && nix develop ../../.. -c cargo build --release)     # iwr-kwin-shot
nix develop -c scripts/e2e/capture-all.sh            # ~20 min, displays 180-189, writes docs/verification/phase1/capture
IWR_CAPTURE_ONLY=portal-kde nix develop -c scripts/e2e/capture-all.sh   # one step, matrix rebuilt
```

Each step also runs alone: `capture-window.sh <cosmic|sway|hyprland> <display> <out>`, `capture-portal.sh <display> <out>`, `capture-geometry.sh <comp> <display> <out>`, `capture-niri-portal.sh <display> <out>`, `capture-niri-probe.sh <display>`.

## Not covered

- **Scale ≠ 1, fractional scaling, multiple outputs, rotated outputs.** `FrameGeometry` carries the scale and output-local/global conversion is implemented, but every test ran on one 1280×800 output at 0,0 and scale 1. The `Transform` code for 90°/270° is unit-tested only. The same goes for XWayland coordinates at scale ≠ 1, a known S5 risk.
- **dmabuf.** Every path uses shm. A delivered ext-image-copy-capture frame is copied twice (pread, then into the upright frame) and a PipeWire frame once; at 800×500 and 30 fps each copy is about 48 MB/s.
- **niri streaming:** see the table above. **The GNOME and COSMIC portals** were not re-run with pipewire-rs; Phase 0 ran them with GStreamer.
- **Geometry freshness.** It is up to 250 ms stale between queries. (2026-12-02: still the cadence, now on a background thread that also wakes on COSMIC toplevel events; each frame carries the age of its geometry: [phase2/geometry.md](../phase2/geometry.md).) COSMIC sends geometry only at the end of a move (S5).
- **Partial damage from a real game.** The stimulus always damages everything. Real DRM sessions: everything ran nested or headless.
- **Wine/Proton games.** `x11-game` stands in for them.

## Harness changes

- `tools/capture-probe` (`iwr-capture-probe`): the test driver. It is a new workspace member and depends on `image` for PNGs.
- `tools/stimulus`: `--animate-fps N` draws a binary tick strip and logs tick times. It adds dependencies on `futures` and Linux `rustix`; without the flag, nothing changes.
- `scripts/e2e/capture-{all,window,portal,geometry,niri-portal,niri-probe}.sh`.
- `scripts/nested/session.sh`: `IWR_NIRI_DBUS=1` adds niri's `debug { dbus-interfaces-in-non-session-instances }`, so its Mutter-compatible D-Bus API is served on the private bus. Off by default.
- `spikes/geometry/scripts/session-xw.sh`: its sed no longer matched session.sh's KWin line after `--no-lockscreen` was added, so `--xwayland` was silently missing and the script exited. Fixed.
- No flake changes. pipewire-rs needs libclang for bindgen, and the default shell already sets `LIBCLANG_PATH`.

## Isolation

Every session used displays 180–189 with runtime dirs `/tmp/claude-1000/iwr-rt18N`, a private session bus and no system bus.

- **Audits.** The isolation audit passed for each window-capture session and for the KDE portal run, while the clients held their sessions.
- **Host journal.** `journalctl --user` shows no line from any harness program for the whole working window (21:50–23:05). After every run, a scan of `/proc/*/environ` found no process left with an `iwr-rt18*` runtime dir.
- **USB enumeration.** xdg-desktop-portal 1.22 enumerated the host's USB devices from sysfs at startup. This is read-only and visible in its log; nothing was opened. Noted in agent-notes/capture.md ("Capture tests").
