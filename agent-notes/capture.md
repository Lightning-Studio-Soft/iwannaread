# Capture and portals
Read before working on iwr-capture, X11 capture, Windows capture (WGC, DXGI), capture cards (V4L2), the console path, ScreenCast or GlobalShortcuts portals, or headless GNOME.

## Capture tests

`iwr-capture`, report in `docs/phase1/capture.md`. `scripts/e2e/capture-all.sh` runs them all on displays 180–189 and writes `docs/verification/phase1/capture/results.json`.
- `iwr-capture-probe` (`tools/capture-probe`) drives the crate inside a harness session (`window`, `output`, `portal`, `geometry`, `locate`, `compare`). It refuses to run outside an `iwr-rt*` runtime dir, on the live bus or on `DISPLAY=:0`.
- `iwr-stimulus --animate-fps N` draws a tick strip at the window's top-left corner: 18 cells of 12 px, a red guard, 16 bits and a green guard. It logs `{"event":"tick","n","mono_ns"}`, and `iwr-capture-probe … --ticks game.jsonl` decodes the strip to measure the time from game tick to frame.
- iced/wgpu clients damage their whole surface on every frame, so compositor damage for the stimulus is always the full window. For exact partial damage, use the S5 `wl-game --animate-fps`.
- Tiling compositors (sway, Hyprland) resize a window after it maps, and the game lays itself out again. Wait until its `resized` events stop before taking a reference frame.
- COSMIC's ext-image-copy-capture answers every request at once, the first two frames of a session carry full damage, and frames without damage are stamped with `CLOCK_REALTIME`. `iwr-capture` normalises all of this.
- KWin's portal window streams include the title bar (800×536 for an 800×500 window). They carry `SPA_META_VideoDamage` and a header PTS. With types WINDOW|MONITOR, the KDE picker shows the monitor card on top; the game's card centre is 504 px below the dialog's top edge, and one click selects it and accepts.
- niri: `IWR_NIRI_DBUS=1 scripts/nested/session.sh start niri …` serves niri's Mutter-compatible D-Bus API (ScreenCast, Shell.Introspect, DisplayConfig) on the private bus, through the debug flag `dbus-interfaces-in-non-session-instances`. Never use `niri --session`: it touches the real systemd user session.
  - xdg-desktop-portal-gnome's picker then works on niri with `GSK_RENDERER=cairo`; with Vulkan, niri drops the picker's connection.
  - Nested niri still cannot stream: "no GBM device available".
- xdg-desktop-portal 1.22 enumerates the host's USB devices from sysfs at startup (read-only; visible in the frontend log).
- wayland-client: `ReadEventsGuard::read()` can return `WouldBlock` even after `poll` reported the socket readable. That means "nothing to read", not an error.
- Capture frames carry `Frame::source` and `Frame::geometry`; in-place drawing needs `CaptureSource::excludes_overlays()` (AGENTS.md "Conventions").
- **Frame pixels are shared** (`Frame::data` is a `FrameData`, an `Arc<Vec<u8>>` that derefs to `[u8]`; read-only once built: copy with `.to_vec()` to edit). Sources keep their last frame for idle repeats by cloning it, which copies no pixels. Sources get buffers back through `FramePool` (`take`, `recycle`, `keep_last`) once the consumer has dropped the frame. Per-frame figures at 1080p, no compositor needed: `cargo run --release -p iwr-capture --example copy_cost` (window path 24.9 MB to 72 B a frame, idle repeat 16.6 MB to 0); the regression tests are `crates/capture/tests/copies.rs`.
- **Each source reads its buffer once, only the crop** (`Transform::read_region`/`apply_region_into`, report `docs/phase2/capture-cost.md`). The window/output path maps its shm memfd read-only (`wl::ShmBuffer::bytes`, sealed against shrinking) and reads it straight into a pooled buffer with the output's transform undone, in one pass (128×128 tiles when the axes swap), and with a region reads only the region; a region with no damage is not read at all. The portal copies only the stream's `SPA_META_VideoCrop` out of the mapped PipeWire buffer into a buffer from the stream thread's pool (`PwStream::recycle` gives delivered frames back). Build a crop's frame with `Frame::cropped(PixelRect, data)`, the metadata half of `Frame::crop`. Steady state allocates no pixels on any path (copies.rs asserts < 4 KB a frame).
- The portal does not hold the `pw_buffer` (zero-copy): buffers are unmapped when the stream renegotiates or stops, while frames live on in the pipeline; the reasons are in the report. KWin's window streams carry no crop meta, so the crop copy is proven by unit tests (`copy_buffer_tests`, Miri) only.
- **Timing and tests:** `taskset -c 0-3 cargo run --release -p iwr-capture --example capture_cost` (before/after per path, 1080p and 4K, all 8 transforms, with and without a crop; checks both give the same pixels). Live: `scripts/e2e/capture-rotated.sh <N> <out>` on nested sway compares output frames under all 8 transforms with grim and with each other. sway's `transform 90` is clockwise and reaches clients as `WL_OUTPUT_TRANSFORM_270`.

## Capture cards (V4L2)

`iwr_capture::v4l2::V4l2Source`, report in `docs/phase2/capture-card.md`.
- **Never open the host's `/dev/video0` or `/dev/video1`**: they are usually a webcam, and opening a camera can switch it on. Never guess the device. Listing reads sysfs only (`v4l2::list_devices`); unit tests use a fake sysfs tree. Device tests run only in the KDE VM, on its v4l2loopback node `/dev/video20` ("iwr HDMI sim").
- `iwr-hdmi-sim` writes 1080p60 YUYV/NV12/MJPEG scenes into it, and `iwr-capture-probe v4l2 list|info|capture` reads them back. The probe refuses video0/video1 and any non-loopback node without `--allow-hardware`.
- With `exclusive_caps=1`, the node is output-only until a writer has set a format, then capture-only: start the simulator first.
- v4l2loopback keeps the writer's `colorspace` but reads back `ycbcr_enc` and `quantization` as Default, so a full-range test source needs `--range full`. Buffer timestamps are `CLOCK_MONOTONIC`, taken at `write()`.
- Reproduce: copy release builds of both tools to `.cache/vm/kde/bin`, then `run.sh ssh 'bash /repo/scripts/vm/kde/capture-card.sh /tmp/cc'`, `run.sh fetch`, `capture-card-compare.sh` and `capture-card-collect.sh` (`scripts/vm/kde/`).
- The VM's `/repo` is the main checkout. To test from a worktree, point `sharedDirectories.repo.source` in `configuration.nix` at it, rebuild, and change it back before committing.
- **A real card, on a real KDE desktop** (MACROSILICON MS2109 USB 2 stick, `docs/phase2/capture-card.md "Real hardware"`):
  - MJPEG 1080p60 is negotiated; YUYV tops out at 10 fps.
  - USB runtime autosuspend left it unable to wake on an AMD xHCI controller, so `STREAMON` failed with EBUSY. Fixed by rebinding `xhci_hcd`, then a udev rule setting `power/control=on` for 345f:2109 (agent-notes/machines.md "Real KDE desktops").
  - ffmpeg can't read it at all (`VIDIOC_G_INPUT` EBUSY).
  - A black frame of mean luma about 4 is the stick's own "no signal".
- How the pipeline and overlay use a card: agent-notes/pipeline.md "A capture card in the pipeline", agent-notes/app.md "External sources".

## The whole console path

`scripts/vm/kde/console.sh OUT vn|rhythm` in the KDE VM (report `docs/phase2/console.md`; the VM: agent-notes/machines.md "KDE Plasma VM"). It needs release `iwannaread` and `iwr-hdmi-sim` in `.cache/vm/kde/bin`, plus `IWR_CHROMIUM`.
- `iwannaread run` reads the card saved in a private `config.toml`, and the script steps the simulator line by line through `--stdin`.
- Look at its screenshots, not only its checks. The first runs passed while the mirror hid a speaker's name and broke "Perfect!" mid-word.
- `cmp` the binary in `.cache/vm/kde/bin` with `target/release` before trusting a run: a lost `cp` once left the old build in place.
- **Real screenshots:** `IWR_IMAGES=.cache/screens/<game> console.sh OUT images`, scored against a `truth.tsv` beside them. A `-` line marks a screen with nothing OCR can read, such as a stylised title logo; there the app must show nothing. a commercial game's official screenshots are in `.cache/screens/real-game/` (its report is not published: it shows a commercial game). Never commit game screenshots or mirrors of them; commit only text results.
- `IWR_TRANSLATOR=openrouter IWR_ENV_FILE=/repo/.env` runs the LLM engine. The VM reaches the internet through QEMU's user network. `scripts/vm/kde/compare-engines.sh A B` lines up two runs block by block.
- `IWR_GLOSSARY` (an id, or a `.toml` path in the repo) picks a glossary (agent-notes/pipeline.md "Game glossaries").

## Portal tests

ScreenCast with a real backend: `spikes/capture/portal-persist/scripts/portals.sh start <kde|cosmic|gnome> <state> <persist>` starts xdg-desktop-portal, the backend, PipeWire and WirePlumber (hardware monitors off) on the session bus. `scripts/run.sh <desktop> <N>` runs the automated picker test.
- **The harness KWin can't screencast.** It composites with QPainter on Xvfb, and KWin refuses screencasts without OpenGL. Use `spikes/capture/portal-persist/scripts/kwin-virtual.sh` (`kwin_wayland --virtual`, GL on renderD128); screenshots there come from `iwr-kwin-shot` (ScreenShot2).
- xdg-desktop-portal-gnome needs `GDK_BACKEND` unset or exactly `wayland`; with `wayland,x11` it exposes settings only.
- The COSMIC picker is a layer-shell surface that no window list shows, so detect it by screenshot diff. The GNOME picker lists its own window first.
- Portal window restore keys: KDE matches app id plus title; GNOME matches the shell app id (`window:N` without a `.desktop` match, which changes every launch); COSMIC matches per-instance identifiers, which never survive a relaunch.

## X11 capture

`iwr_capture::X11Capture` (`crates/capture/src/linux/x11/`, report `docs/phase2/x11-capture.md`): Composite window pixmap or root crop, MIT-SHM reads of only the crop, DAMAGE for exact damage. Picked by `default_backend()` and `CaptureChoice::Auto` only when `x11_session()` (`DISPLAY` set, `WAYLAND_DISPLAY` unset or empty); `run --capture x11` forces it.
- **Run:** `nix develop -c scripts/e2e/x11-capture.sh <N> [out]` (uses :N and :N+1; this lane used 280–281) after `cargo build -p iwr-capture-probe -p iwr-stimulus -p iwr-minigames --bins` and `cargo build -p iwr-pipeline --example live`. Sessions by hand: `scripts/x11/session.sh start <N> <state> [openbox|none] [WxH] [dpi]`, then `source <state>/env`; `stop <state>` kills by saved PIDs. Probe: `iwr-capture-probe list|window|output --backend x11` (`--mask-pid`, `--own-window X,Y,W,H[,RRGGBB]`).
- **Run binaries inside `nix develop`:** x11rb uses libxcb (`dl-libxcb`), which is not on the system library path.
- **Xvfb needs `-noreset`:** without it the server resets when its last client leaves, and the next client (openbox) fails with "Failed to open the display". Xvfb listens only on the abstract socket here (`-nolisten unix`), which x11rb's pure-Rust transport cannot reach: hence libxcb.
- **openbox is `IWR_OPENBOX`, not a shell package:** as a package its libraries joined `NIX_LDFLAGS` and the linker failed with "posix_spawn: Argument list too long" (`COLLECT_GCC_OPTIONS` over the 128 KB per-string limit).
- **libxcb:** drain `poll_for_event()` before polling the fd; events already read into libxcb's queue never wake `poll`.
- **Handles are `x11:0x…`** (`x11_handle`, `x11_handle_of`); the geometry provider takes them directly instead of matching titles. `iwr-stimulus` sets no `WM_CLASS`, so its `app_id` is empty: match it by title.
- **Geometry on an X11 session** is the XWayland provider with no Wayland outputs: outputs are RandR monitors, logical = root pixels / (`Xft.dpi` / 96) (capture.md "Window geometry").
- **Masks** (output mode) are this process's windows, found by pid via X-Resource `QueryClientIds`, then `_NET_WM_PID`, including the WM frames that hold them; they are painted `MASK_PIXEL` (black), so evidence uses Xvfb's white root (`-wr`) to tell a mask from the background.
- **Not seen:** Wayland windows under XWayland (GNOME, KDE Wayland): the portal stays the path there.

## Window geometry

Where a window capture lies on screen comes from a chain of providers (`crates/capture/src/geometry/`; what each compositor's source returns: `docs/spikes/S5-wayland-window-geometry.md`; live evidence: `docs/phase2/geometry.md`). Order, built by `linux::geometry::assemble()` (called by `detect()`), first answer kept:
1. **The compositor IPC** (COSMIC, sway, KWin, Hyprland, niri floating only). First, because only the compositor knows its fullscreen state, and it answers in logical units.
2. **XWayland** root coordinates, for X11 games the IPC can't answer; never under xwayland-satellite (niri). `xwayland.rs` converts X pixels to logical (`x_to_logical`: through the same-named RandR monitor and output, else one factor, the outputs' logical bounding box over the X root): where X11 apps scale themselves (KWin) X coordinates are physical pixels. Fullscreen there is `_NET_WM_STATE_FULLSCREEN`, or the converted rect within 1 px of its output's rectangle (position too, not size alone).
3. Image search, fed by the caller.

Portal picks: the ScreenCast portal names no window, and KDE's streams carry only `source_type`.
- For a window stream the caller didn't name, `PortalCapture` asks for a picked window: `picked_window_query`, with the app id hint from the node's `media.name` (`kwin-screencast-<desktop file>`, read by `pw.rs`; `node.name` is KWin's process) and the frame size.
- Only KWin answers picks. It answers when exactly one window fits the frame size × its output's `devicePixelRatio`, and never guesses between two. XWayland and the others decline.
- Where nothing answers (GNOME, other portals), the fullscreen check places a pick only when its frame is exactly one output's pixels (the mode, logical size × scale) and no other output fits at all (`fullscreen::resolve_for`; a logical-size match may be a smaller window at 200 %). Live on headless GNOME: a fullscreen Wayland game is placed, a windowed one is unplaced (docs/phase2/followups.md). GNOME's window streams carry the window's size (crop metadata applied by `pw.rs`), not the monitor's.
- Unplaced, the bar keeps a short note and offers "Translated copy" (`ctl mirror-unplaced`): the pipeline then sends the frame as a capture card's until a place is known.
- KWin's window capture shows `frameGeometry` (title bar included), so the content is the frame when the size fits it.
- A window frame without geometry is never placed. The pipeline sends no `GameRect`, area or boxes for it, and after `PLACE_WITHIN` (2 s) sends `GameUnplaced`. The overlay then skips the area step, drops the area, refuses the picker and shows a notice.
- Tests: `kwin::tests`, `fake_capture` `nothing_is_placed_before_the_window_geometry_and_the_area_lands_on_the_window` and `a_window_that_cannot_be_placed_draws_nothing_over_the_screen_and_says_so`. Live: `docs/phase2/kde-box.md`.

**Fullscreen** (`geometry/fullscreen.rs`: the frame's size equals an output's) is listed first in `ChainProvider::order` but only checks the answer above.

The fullscreen rule. A size alone proves little: a game windowed at the desktop's resolution (common for Wine games) has the output's mode as its buffer but sits under a title bar, and a 1280×720 window at 150% has a 1920×1080 buffer, the logical size of a 4K output at 200%.
- A source that found the window and says it is **not** fullscreen wins, whatever the size. COSMIC, KWin, sway and Hyprland report the compositor's state; XWayland reads the WM state and position; niri answers only for floating windows.
- Compare like units: the frame (buffer pixels) with an output's **mode** turned to its logical orientation (`shown_mode`: a portrait output reports its mode landscape), or with its **logical size** (an unscaled client).
- When a source says fullscreen and names the output, only a match on that output counts.
- When no source knows the output: with one output, a mode or logical match; with several, only a mode match no other output shares.
- Tests: `geometry::chain_tests` (the order with mocks answering like the real providers: IPC over XWayland's guess for a game windowed at desktop resolution, KWin over XWayland pixel coordinates at 200 %, a portrait output, a provider taking 800 ms), `geometry::tests::chain_*`, `geometry::fullscreen::tests`, `linux::geometry::xwayland::tests`.

Every provider answers in logical units. COSMIC reports logical geometry but the content size comes from the capture's buffer pixels: `cosmic.rs` divides it by the output's scale (mode over logical size, so fractional scales count). A COSMIC window on several outputs has one geometry per output: `cosmic.rs` takes the output holding most of it (`pick_output`, ties to the first listed) and that output's scale. sway's toplevel capture gives logical-size frames even for a HiDPI client (scale 1.0 there is right).

Threading: nothing on the frame path waits for the compositor.
- Each window capture session (ext-image-copy-capture, portal) owns a `FrameGeometryTracker` (`geometry/resolver.rs`) whose thread `iwr-geometry` asks the provider every interval (250 ms, `set_geometry_interval`), at once on a frame-size change or reset, and when a `GeometryProvider::event_fds` descriptor turns readable (COSMIC toplevel events, output changes, sway IPC window events, XWayland ConfigureNotify), at most every 16 ms.
- Frame delivery (`geometry_for`) reads the latest answer under a short lock. For a new frame size it passes the last answer on, origin and scale kept, the frame's size, until the thread measures again; not across a fullscreen change (a fullscreen answer, or a new size covering the answer's output): those frames get no geometry until the measure, or a window leaving fullscreen showed at 0,0 for a moment (`resolver.rs` `bridges`; tests `leaving_fullscreen_*`, `entering_fullscreen_*`).
- `measured_at` is the monotonic time the query started. Setup waits up to 1 s for the first answer (`prime_with`); `stop()` pauses; the thread is never joined.
- No busy loops: only a query reads a provider's descriptors, so the thread watches them only while it can query (a query and a frame size; COSMIC's socket is readable after a change to any window). After `pause()` or `reset(None)` it wakes once a second. An event's query that leaves them readable mutes them until the next cadence query. Test: `resolver::tests::a_readable_provider_socket_never_makes_the_thread_spin` (the old loop: about 180,000 passes in 300 ms paused, `docs/verification/phase2/geometry/spin-before-fix.txt`).
- Provider waits are bounded anyway: COSMIC syncs with a 1 s timeout, KWin's D-Bus calls 2 s.

Outputs: one `OutputSet` (`linux/geometry/outputs.rs`) serves `OutputTracker` (the chain's, XWayland's and output captures' outputs) and COSMIC: added `wl_output` globals are bound, removed ones dropped (released on v3+). `OutputTracker::poll` reads changes already received, no roundtrip.

Live checks: `docs/verification/phase2/geometry/{sway-live,locate-logical,check,cosmic-live}.sh` (`docs/phase2/geometry.md`).
- sway caps floating windows below the output's size: `swaymsg floating_maximum_size -1 x -1`.
- `iwr-capture-probe` refuses even offline `locate` unless `XDG_RUNTIME_DIR` contains `/iwr-rt`.
- `iwr-stimulus` is not HiDPI-aware; foot (`-o resize-by-cells=no`) is.
- sway starts XWayland lazily, and an X11 window mapped before its XWM is up is never managed: wait for root `_NET_SUPPORTING_WM_CHECK` (`xwayland_ready` in `sway-lib.sh`). Never test `/proc/<pid>/environ` with `tr | grep -q` under `pipefail` (`tr` dies of SIGPIPE, the match counts as failure); `session-xw.sh` uses `grep -qxz`.
- More live scripts: `sway-x11-live.sh`, `sway-rotated-live.sh`, `sway-events-live.sh`, `hyprland-live.sh` (Lua config: `hl.monitor({..., transform = N})`, `hyprctl dispatch "hl.dsp.window.move({...})"`), `kwin-vm.sh` (the KDE VM; copies the binaries over SSH, since the guest's `/repo` is the main checkout). `iwr-capture-probe` and the `spikes/geometry` clients run in the KDE VM only with `IWR_PROBE_IN_KDE_VM=1` on hostname `iwr-kde`. `--frame-size WxH` stands in for a capture where none is offered (KWin).
- Nested cosmic-comp makes one output: its x11 backend needs DRI3 (Xvfb has none) and falls back to winit, one window. Two-output COSMIC needs a real or VM session.

Events: `GeometryProvider::event_fds` wakes `iwr-geometry` (at most every 16 ms), never the frame path.
- sway: a second IPC connection subscribed to `window`, `output`, `workspace` (`sway.rs`). sway 1.12 sends no window event for a floating move (`move position`, floating `move <direction>`, a drag) or a resize: those wait for the cadence.
- XWayland: SubstructureNotify on the root, StructureNotify and PropertyChange on the found window; the XCB connection's fd. Drain with `poll_for_event` after the query: reply waits queue events inside libxcb, and the fd won't show them.
- A chain calls `drain_events` on the providers it did not ask, so their sockets don't stay readable.
- Tests: `sway::tests::a_window_event_wakes_the_thread_well_before_the_cadence`, `geometry::tests::chain_drains_the_events_of_the_providers_it_did_not_ask`.

Hyprland: `j/monitors` gives `width`/`height` as the mode, unrotated, and `x`/`y` logical; `monitor_rect` swaps for odd `transform`, then divides by `scale` (tests on recorded JSON in `linux/geometry/testdata/`).

## GlobalShortcuts and other portal facts

- GlobalShortcuts needs a registered host app id plus its `.desktop` file (with `portals.sh`, in the persist dir's `data/applications`). The app id is `com.lightningstudiosoft.iwannaread`.
- KDE shows its dialog only for shortcuts it hasn't seen.
- GNOME allows one BindShortcuts per portal session, and Shift+Ctrl+Alt+R is Shell's screen recorder.
- GNOME's dialog provider (`gnome-control-center-global-shortcuts-provider`) can't be D-Bus-activated on a private bus: start it before each bind.
- A just-mapped GNOME window reports 0×0; wait for a real size before clicking.
- KDE's shortcut facts on a real desktop (four-int key sequences, shortcuts kept with no key): agent-notes/machines.md "Real KDE desktops".

## X11 global hotkeys

- `iwr_bus::x11::X11Hotkeys` (Linux): `XGrabKey` on the root window through `x11rb` over libxcb (`dl-libxcb`, as in iwr-capture). Not the `global-hotkey` crate: its X11 thread sleeps 50 ms between looks (about 20 wake-ups a second), reports success when it cannot open the display, and uses one process-wide channel. Here `wait` blocks and the reader thread blocks in `wait_for_event` (0 wake-ups in 2 s idle, `crates/bus/tests/x11_hotkeys.rs`). Windows and macOS will use `global-hotkey` (phases 3 and 4).
- A grab matches the exact modifier state and X counts Num Lock and Caps Lock as modifiers: grab each key under the four lock states. Another client holding the key gives `BadAccess` on the checked `GrabKey`: that action comes back from `register` with an empty trigger (the app already shows those as keyless, `HotkeysKeyless`), the others are grabbed, and `X11Hotkeys::held()` says why. Any other refusal of one key (the keyboard has no key for it, or the server answers the grab with another error) does the same, with the key released from all four lock states and a sentence in `held()`. Two actions with one trigger in a call, or a bad trigger, are errors before anything changes (earlier grabs stay); a dead X connection is an error for the whole provider, with nothing grabbed.
- x11rb's pure-Rust `RustConnection` cannot reach an Xvfb here: it listens only on the abstract socket (`@/tmp/.X11-unix/X<n>`), which only libxcb tries. Use `XCBConnection`.
- Start the test Xvfb with `-noreset`: when the last client leaves, the server resets and refuses connections for a moment (a probe connection then breaks the next one).
- Hold detection: XKB `DetectableAutoRepeat` makes a held key one press; the reader also ignores a key until its release.
- The app uses it only on a real X11 session (`WAYLAND_DISPLAY` unset) with no portal: under XWayland a root grab sees keys only while an XWayland window has focus (`shell.rs` `is_x11_session`). Alt is Mod1 and Super is Mod4, as on every shipped layout.
- Tests and evidence: agent-notes/testing.md "Commands" (`x11_hotkeys`), docs/verification/phase2/x11-hotkeys/.

## Headless GNOME

`nix develop .#gnome`:
- Start it with `scripts/gnome/session.sh start 110 .cache/sessions/gnome`, then `source .cache/sessions/gnome/env`.
- It gives XWayland on `DISPLAY=:110`, `WAYLAND_DISPLAY=wayland-iwr`, private buses, and an audit that refuses any session reaching outside its runtime dir. Each session uses displays N and N+1.
- Probe with `scripts/gnome/{windows,eval,shot,scale,input}.sh`. `input.sh` drives Mutter's own virtual devices; XTEST only reaches X clients.
- GNOME 48/49/51 recipes are in `spikes/x11-overlay/scripts/run-matrix.sh`.

## Windows capture

`crates/capture/src/windows/`, report `docs/phase3/capture.md`. `default_backend()` on Windows is `WindowsCapture`: Windows.Graphics.Capture (`wgc.rs`) for a window (`CaptureTarget::Window`, handle `0x…` from `list_windows`) or a monitor (`Output { name }`: `\\.\DISPLAYn`, empty for the primary), DXGI desktop duplication (`dxgi.rs`) for a monitor when WGC is missing or refuses.
- **Units.** Every query runs Per-Monitor V2 aware on its thread (`win32::DpiAware`), so window and monitor rectangles are physical pixels. Logical: a monitor's origin is its physical origin over the smallest scale of all monitors, its size its pixels over its own scale (`maths::logical_layout`, the X11 rule). A window converts with its monitor's own scale (`maths::to_logical`, the same formula as `iwr_surface::output::physical_to_logical`). The Win32 overlay backend must use the same monitor origins, or boxes land offset on a mixed-DPI desktop.
- **Window frames are content-only.** A WGC window frame shows `DWMWA_EXTENDED_FRAME_BOUNDS` (title bar and borders, no shadow) from pixel 0,0; the client area is cut out on the GPU (`maths::client_in_frame`, `d3d::Staging::read` copies only that box), as ext-image-copy-capture gives on Linux. Borderless games: the whole frame.
- **Damage is exact:** each read is compared with the last frame (`maths::changed_rect`), so a game redrawing a still picture yields only idle frames.
- **Geometry** comes from user32 and DWM on the frame path (microseconds), not from a thread: `Win32WindowProvider`, and the WGC session polls the window every 50 ms while it waits, returning an idle frame with the new geometry after a move, a resize, a monitor change or a minimise (geometry `None` while minimised). Monitor frames carry the monitor's logical rectangle, provider `output`.
- **DXGI on an HDR desktop** (docs/phase3/capture.md "HDR monitors"): the desktop is FP16 scRGB, and the 8-bit `DuplicateOutput` clips it (SDR content about 3x too bright in linear light). `dxgi.rs` reads the colour space (`IDXGIOutput6::GetDesc1`), duplicates an advanced-colour output in FP16 (`DuplicateOutput1`) and converts at the SDR white level (`maths::ScrgbToSrgb`); it refuses rather than return clipped colours. WGC's BGRA8 frames are right as they are. The SDR white level changes with Windows' SDR brightness slider without ending the duplication: it is read again each second (`maths::WhiteLevelWatch`), as are the monitor's place and scale.
- **WGC frame sizes** (docs/phase3/capture.md "Frames in an older, smaller buffer"): after a `Recreate`, the pool can still hand out frames whose texture is smaller than `ContentSize` (a minimised window's 256x45 after the restore; a window resized for a new DPI in its old buffer). Read `GetDesc` and never crop past the texture. A window frame gives the part it holds with that part's geometry (`maths::held_part`, `part_geometry`); dropping it instead starves a window that doesn't repaint, and an idle repeat then stretches an older frame. A monitor frame that doesn't fit is dropped.
- **WGC threads:** `start` and `next_frame` each join the MTA once per thread (`join_mta`); every object the session keeps is agile, so a capture may be polled from another thread (docs/phase3/capture.md "Threads and apartments"). The MTA is kept for the whole process (`CoIncrementMTAUsage`, once): the windows crate caches WinRT factories process-wide, and when the last MTA thread ended COM unloaded their DLLs, so the next capture thread crashed with an access violation (test `the_capture_check_survives_the_threads_that_made_it`, run it on the PC: Wine has no WGC).
- **Monitor geometry during a capture:** a scale or layout change moves a monitor's logical rectangle without ending a WGC or DXGI capture. Both read the monitor's place and scale again each second (`maths::PlaceWatch`), WGC also on a new frame size and DXGI after `ACCESS_LOST`; never keep the values from `start` (docs/phase3/capture.md "Monitor captures after a DPI or layout change"). A partial window frame can leave the pipeline's read region empty until a whole frame comes ("Known limit: a partial window frame and the read region").
- **Timing checks on a busy PC:** check that a frame's time is on the QPC clock and between `StartCapture` and its arrival, not its age at delivery; Windows sometimes hands the first frame over 1 to 1.5 s after composing it. Timed steps wait for a first frame. One monitor per desktop run: `WINCAP_MONITOR=primary|secondary`.
- **Overlays:** `excludes_overlays()` is true for windows and monitors, because the overlay sets `WDA_EXCLUDEFROMCAPTURE`, which WGC and DXGI honour (S7). A Win32 overlay that doesn't set it would be read by OCR in monitor captures.
- **Clock:** WGC's `SystemRelativeTime` is 100 ns QPC ticks and DXGI's `LastPresentTime` raw QPC (`clock::qpc_ticks`); both land on `clock::monotonic_now`.
- **Tests:** `maths.rs` holds the platform-free half and is compiled on every OS (`windows_maths` in lib.rs), so `cargo test -p iwr-capture` runs it on Linux; WGC needs a desktop session, so nothing opens a capture in unit tests (session 0 over SSH and Wine have none). Real runs: `IWR_WIN_HOST=… nix develop -c tools/capture-probe/windows/run.sh <out>` (builds the probe, the S6 game and the S7 overlay, runs `tools/capture-probe/windows/desktop.ps1` on the desktop through `windows-session.ps1`; agent-notes/machines.md "Windows test machine" applies). `iwr-capture-probe list` names only windows titled `GAME…`; `output` writes a PNG only of a `--crop`.

## macOS capture

`crates/capture/src/macos/`, report `docs/phase4/platform.md`. `default_backend()` on macOS is `SckCapture` (ScreenCaptureKit): a window (`cg:<window number>` from `list_windows_macos`) or a display (`Output { name }`: the display id in decimal, empty or `main` for the main display).
- **Units.** Quartz global coordinates (points, origin at the main display's top left) are iwannaread's logical space as they are; a display's scale is its mode's pixel width over its bounds' width (`maths::scale_of`). Frames are real pixels: the stream size is set from the window's points times that scale (`scalesToFit` off).
- **Window frames include the title bar**: no public API gives another app's content rectangle without Accessibility. `geometry.content` is the window rectangle.
- **Geometry** is polled every 50 ms from `CGWindowListCopyWindowInfo` while frames are awaited (idle frames with fresh geometry, `None` while minimised: `optionIncludingWindow` gives an empty list then, so only a window missing from `optionAll` too is closed; a window its app closed but keeps looks minimised: `maths::window_state`); a size change calls `updateConfiguration`.
- **Overlays:** never rely on `sharingType = .none`: ScreenCaptureKit is reported to record such windows since macOS 15 (26.6 left one out of another process's display capture). A window capture shows one window; a display capture excludes this app when `SCShareableContent.applications` lists it (no gap; `excludes_overlays()` true). Otherwise it excludes each of its windows as a best effort (rebuilt at most once every 3 s when the window list shows one it misses, `maths::RebuildLimiter`; frames older than the new filter dropped), and `excludes_overlays()` is false with a warning logged once: the list is read when a frame is taken, not when it was drawn, so a short-lived window of ours can be in a frame. Proof run: `tools/capture-probe/mac/run.sh`, whose own-process check uses `game --overlay shown --self-capture-when FILE` (a hidden panel is left out anyway, so it proves nothing).
- **Hotkeys** (`crates/bus/src/machotkey.rs`): macOS 15 refuses `RegisterEventHotKey` for Option or Option-Shift alone (`eventInternalErr`, -9868, on purpose), 26.6 accepts them; the macOS defaults are Control-Shift (`iwr_store::settings::DEFAULT_HOTKEYS_MACOS`). A refused key is left keyless with a sentence and never unbinds the others. `CopySymbolicHotKeys` follows the Create rule: release its array.
- **Permission:** Screen Recording belongs to the app that runs the capture (a Runner bundle started with `open`, not an SSH shell: agent-notes/machines.md "Mac test machine"). Without it `start` fails with `CaptureError::NotAllowed`, whose text is `iwr_capture::NO_PERMISSION` (what to allow and where).
- **One capturing process per program:** while a process that captured a display and stopped is alive, a second process of the same executable hangs in `startCapture` (macOS, not ours). In tests end the first one before starting the next.
- **Clock:** `CLOCK_UPTIME_RAW`, ScreenCaptureKit's host time, in both `iwr_capture::clock` and `iwr_bus::clock`.
- **Tests:** `maths.rs` is platform-free and compiled on every OS (`macos_maths` in lib.rs). `cargo clippy -p iwr-capture -p iwr-bus --lib --target aarch64-apple-darwin` works from Linux (no C); `--all-targets` for iwr-capture fails building criterion's C. Desktop runs: `tools/capture-probe/src/mac.rs` (`game`, `list`, `displays`, `window`, `output`) and `crates/bus/examples/mac_platform_probe.rs` (hotkeys, menu-bar item, presses, `--post` to inject a key: function keys need the fn flag, 0x800000, and an injected key's modifiers stay set until a flags-cleared event, which the probe posts). `tools/capture-probe/mac/run.sh <out-dir>` runs them all with checks.
