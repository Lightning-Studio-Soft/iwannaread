# Spike: capture without dialogs

Date: 2026-10-08. Phase 0, item "Capture" in [`ROADMAP.md`](../../ROADMAP.md).

**Question.** Can iwannaread capture the game window, without a portal dialog on every start, and keep its own overlay out of the frames?

**Answer.**
- **COSMIC and sway (wlroots):** yes. `ext-image-copy-capture-v1` with a foreign-toplevel source captures one window, needs no dialog and no portal, and never contains the overlay. In the test, 0 of the 60 000 overlay pixels reached the window frames; all 60 000 appear in an output capture taken at the same moment. The damage rectangles were exact on both compositors.
- **niri 26.04 and KWin 6.7.5:** no. Neither offers `ext-image-copy-capture`, so they need the portal.
- **Portal (xdg-desktop-portal-wlr 0.8.4 on sway):** `persist_mode=2` plus a restore token restores a **monitor** source with no picker, even after every daemon has been restarted. A **window** source gets no token on xdpw 0.8.4, so the picker would appear on every start.
- **COSMIC, KDE and GNOME portals, run with the picker clicked by injected input** ([below](#portal-window-persistence-automated-picker)): all three issue a restore token for a window, and a later run with the same game window open starts with no picker. After the game relaunches:
  - **KDE** restores with no picker, even after a full compositor restart, because it matches app id plus title;
  - **GNOME** does too when the game has a `.desktop` match, and re-prompts otherwise;
  - **COSMIC** always re-prompts: it keys on per-instance `ext_foreign_toplevel` identifiers. On COSMIC the app uses dialog-free toplevel capture instead.

## Results

| | cosmic-comp 1.9.0 (nested, winit) | sway 1.12 (headless, GPU) | niri 26.04 (nested) | KWin 6.7.5 (nested) |
|---|---|---|---|---|
| `ext_image_copy_capture_manager_v1` + toplevel source manager | yes ([globals](../verification/phase0/capture/globals-cosmic.txt)) | yes ([globals](../verification/phase0/capture/globals-sway.txt)) | **no** ([globals](../verification/phase0/capture/globals-niri.txt): only wlr-screencopy, which is output-only) | **no** ([globals](../verification/phase0/capture/globals-kwin.txt): none of the capture globals are visible to a normal client) |
| Window captured with no dialog | **works**: 800x500, content only, no title bar | **works**: 1276x773 (sway tiles the window), content only | n/a | n/a |
| Overlay excluded (magenta pixels in window frames / output frame) | **0 / 60 000** ([result](../verification/phase0/capture/toplevel-cosmic-result.json)) | **0 / 60 000** ([result](../verification/phase0/capture/toplevel-sway-result.json)) | n/a | n/a |
| Damage rectangles | exact: `[726,430,20,20]` (the animated square); 0 changed pixels outside the reported damage | exact, same rectangle; 0 misses | n/a | n/a |
| Waits for new content before sending a frame? | **no**: frames return at once with empty damage (2.7 ms apart unthrottled) | **yes**: one frame per game commit (106 ms apart for a 10 fps game) | n/a | n/a |
| `presentation_time` clock | **mixed**: monotonic on damaged frames, CLOCK_REALTIME on undamaged frames (bug) | monotonic | n/a | n/a |
| Buffer formats offered | 4 shm (we used ABGR8888), 0 dmabuf | 1 shm (XBGR8888), 2 dmabuf | n/a | n/a |
| Portal `persist_mode=2` restore, monitor source | not tested (needs the COSMIC portal picker) | **works** with xdpw 0.8.4 | not tested | not tested |
| Portal restore, window source | **token; no picker** while the game window lives; **picker again** after the game relaunches (per-instance identifiers) | **no token** (xdpw 0.8.4 never persists windows) | not tested | **token; no picker**, even after the game relaunches and the compositor restarts |

## 1. ext-image-copy-capture of one toplevel (no portal)

### Method

[`spikes/capture/src/bin/toplevel-capture.rs`](../../spikes/capture/src/bin/toplevel-capture.rs) is a plain `wayland-client` program of about 350 lines. It does the following:
1. Binds `ext_foreign_toplevel_list_v1` and picks the window by app id.
2. Creates the source with `ext_foreign_toplevel_image_capture_source_manager_v1.create_source`.
3. Opens an `ext_image_copy_capture_session_v1` with no cursor.
4. Captures repeatedly into one reused `wl_shm` buffer (memfd).

For every frame it logs:
- the arrival time and `presentation_time`;
- the `transform`;
- the compositor's `damage` rectangles;
- the number of `#ff00ff` pixels;
- the true changed-pixel bounding box, computed by diffing against the previous frame;
- whether every changed pixel lies inside the reported damage.

With `--output` it captures the whole output instead, through `ext_output_image_capture_source_manager_v1`. libwayshot was not used: this spike needed the damage and timing events.

The test scene:
- The game is [`wl-game`](../../spikes/geometry/src/bin/wl-game.rs), a native xdg_toplevel that repaints only a 20x20 square at 10 fps and damages only that square.
- The overlay is the S5 probe ([`probe-overlay`](../../spikes/geometry/src/bin/probe-overlay.rs) `--fill 400,300,300,200`). It is a full-output, click-through layer-shell surface on the `overlay` layer that paints a solid 300x200 magenta box over the game, including part of its dialogue box.

[`spikes/capture/scripts/run-toplevel.sh`](../../spikes/capture/scripts/run-toplevel.sh) runs the whole sequence per compositor:
1. Starts an isolated session through `scripts/nested/session.sh`.
2. Records the globals.
3. Captures the game for 3 s, polled at 30 Hz.
4. Captures the game for 40 frames, unthrottled.
5. Captures the output once.
6. Asserts the results.

### Overlay exclusion

| | Window capture (what OCR sees) | Output capture at the same moment |
|---|---|---|
| COSMIC | ![cosmic toplevel](../verification/phase0/capture/toplevel-cosmic-frame0.png) | ![cosmic output](../verification/phase0/capture/output-cosmic-frame0.png) |
| sway | ![sway toplevel](../verification/phase0/capture/toplevel-sway-frame0.png) | ![sway output](../verification/phase0/capture/output-sway-frame0.png) |

- **Pixel assertion:** `magenta_pixels_max` is 0 over all 90 window frames on both compositors. Each output frame holds exactly 60 000 magenta pixels, which is the 300x200 box.
- **Visual check:**
  - In the window frames, the dialogue-box text under the overlay is intact. This is what Cover mode needs: the pixels underneath, not black.
  - Neither window frame contains the title bar.
  - On sway the window frame is the content area at the tiled size, 1276x773.

### Damage and frame timing

Logs:
- COSMIC: [30 Hz frames](../verification/phase0/capture/toplevel-cosmic-frames-30hz.jsonl), [unthrottled frames](../verification/phase0/capture/toplevel-cosmic-frames-unthrottled.jsonl), [30 Hz summary](../verification/phase0/capture/toplevel-cosmic-summary-30hz.json), [unthrottled summary](../verification/phase0/capture/toplevel-cosmic-summary-unthrottled.json)
- sway: [30 Hz frames](../verification/phase0/capture/toplevel-sway-frames-30hz.jsonl), [unthrottled frames](../verification/phase0/capture/toplevel-sway-frames-unthrottled.jsonl), [30 Hz summary](../verification/phase0/capture/toplevel-sway-summary-30hz.json), [unthrottled summary](../verification/phase0/capture/toplevel-sway-summary-unthrottled.json)

| | COSMIC | sway |
|---|---|---|
| Polled at 30 Hz for 90 frames: interval p50 / p95 | 33.07 / 33.91 ms (paced by our client) | 106.43 / 108.12 ms (paced by the game) |
| Frames whose pixels changed | 29 of 90 | 89 of 90 |
| Frames with non-empty damage | 30. The first two carry full damage, then 28 carry `[726,430,20,20]`. | 90. The first carries full damage, then 89 carry `[726,430,20,20]`. |
| Changed pixels outside the reported damage | 0 | 0 |
| Unthrottled for 40 frames: interval p50 | 2.68 ms; only 1 frame changed | 106.27 ms; 39 frames changed |

What this means for the change gate:
- **sway behaves as the protocol allows.** `capture` blocks until the window has new content, so frame arrival is itself the "something changed" signal.
- **COSMIC answers every `capture` at once.** Frames with no change carry no damage events. The client must pace itself, for example at 30 Hz, and treat empty damage as "no change". Both behaviours are legal: the protocol says the compositor "*may* wait".
- **Damage is accurate on both, so stage 1 of the gate can trust it.** The ext-image-copy-capture damage rectangles are a sound first stage for the five-stage gate.

### Bugs found

- **COSMIC sends the wrong clock on undamaged frames.** cosmic-comp 1.9.0 sends `presentation_time` from `SystemTime::now()` (CLOCK_REALTIME) on frames without damage, and monotonic time on frames with damage. The source is `src/wayland/handlers/image_copy_capture/render.rs:132-140`.
  - In the 30 Hz log, the 30 damaged frames have timestamps of about 95 431 s and the 60 undamaged frames about 1 791 499 432 s.
  - The protocol says monotonic. Clients must not difference timestamps across the two kinds of frame.
  - This is worth an upstream issue.
- **Nested COSMIC output captures are flipped, as reported.** Output captures from nested cosmic-comp (the winit backend) report `transform = 6` (flipped_180, a vertical flip) and the pixels really are upside down, per [the output frame log](../verification/phase0/capture/output-cosmic-frames.jsonl). Window captures report `transform = 0`. A client must apply the transform. `toplevel-capture` does, which is why the output PNG above is upright.

## 2. Portal ScreenCast persistence (headless sway)

Code: [`spikes/capture/portal/`](../../spikes/capture/portal/), a separate workspace (ashpd 0.13.13).

Full log and reproduction:
- [README](../verification/phase0/capture/portal/README.txt)
- [summary.txt](../verification/phase0/capture/portal/summary.txt)
- the daemon configs in [`portal/config/`](../verification/phase0/capture/portal/config/)

The stack, all on a private session bus with the system bus blocked:
- sway 1.12 headless;
- xdg-desktop-portal 1.22.1 and xdg-desktop-portal-wlr (xdpw) 0.8.4;
- PipeWire 1.6.9;
- WirePlumber 0.5.18, with its ALSA, BlueZ, V4L2 and libcamera monitors disabled;
- xdg-permission-store.

The client asks for `persist_mode=2` and hides the cursor. It registers as the host app `io.github.iwannaread.Spike` and saves the token that each `Start` returns. A chooser script that logs every call proves whether a picker ran.

| Phase | Setup | Result |
|---|---|---|
| A1 | Logging chooser, no token | Chooser ran once ([A1-chooser.log](../verification/phase0/capture/portal/A1-chooser.log)). Monitor stream 1280x800 and token `YRSyZG4cG9sx4LEJVr_CDQ` ([A1-start.json](../verification/phase0/capture/portal/A1-start.json)), stored in the permission store under the app id ([A1-permission-store.txt](../verification/phase0/capture/portal/A1-permission-store.txt)). |
| restart | — | Every process stopped: sway, D-Bus, PipeWire, WirePlumber, permission store, xdpw and frontend. Only `$XDG_DATA_HOME` survives. |
| A2 | Same token, fresh stack | **Start succeeded with no chooser run** (no A2 chooser log exists). xdpw logged "restore data available … output_name: HEADLESS-1" ([A2-xdpw.log](../verification/phase0/capture/portal/A2-xdpw.log)). A frame came out of the restored stream: ![A2 frame](../verification/phase0/capture/portal/A2-frame.png) (a terminal printing "PORTAL RESTORE TOKEN RUN A2" and a running clock). |
| A3 | Token again, same stack | No chooser. The frontend returned the same token string as A1. |
| B1/B2 | `chooser_type=none` | Token issued, and restored after a full restart ([B2-xdpw.log](../verification/phase0/capture/portal/B2-xdpw.log)). In this mode xdpw never shows a picker and only offers monitors. |
| C1 | `XDPW_PERSIST_MODE` unset | A token was still issued. The cause is an xdpw bug, below. |
| D1 | Logging chooser picks a window | A window-only stream worked ([D1-frame.png](../verification/phase0/capture/portal/D1-frame.png): the terminal's content, no title bar). **No restore token** was issued ([D1-start.json](../verification/phase0/capture/portal/D1-start.json)), and the permission store stayed empty. |

Findings:
- **A restore token survives a full restart, but only for monitor sources on xdpw.**
  - Window sources never persist on xdpw 0.8.4: it attaches restore data only when the target is an output. The code is `if (persist_mode != PERSIST_NONE && cast->target->output)` at `src/screencast/screencast.c:691`.
  - On wlroots compositors, use ext-image-copy-capture for the window (part 1). Keep the portal for monitor capture, where persistence does work.
- **xdpw 0.8.4 bug: `XDPW_PERSIST_MODE` effectively does nothing.**
  - In `method_screencast_start()`, the `wl_list_for_each_reverse_safe` loop that finds the session has no `break` (`screencast.c:582-587`). Afterwards `sess` points at the list head, and `sess->screencast_data.persist_mode` (`:687`) reads unrelated memory.
  - The reply carried `persist_mode = 21845` ([C1-dbus-persist-messages.txt](../verification/phase0/capture/portal/C1-dbus-persist-messages.txt)), so monitor sources persist whenever the client asks, whatever the variable says.
  - This is worth an upstream issue.
- **Save every token.** xdg-desktop-portal 1.22.1 hands back the same token on each restore. The app should still save whatever each `Start` returns, because the spec calls tokens single-use.

## Manual one-time portal step (COSMIC, KDE, GNOME)

Where the window must come from the portal, the user picks the game once and the app stores the restore token. These steps come from reading the sources in nixpkgs: xdg-desktop-portal-cosmic 1.9.0, xdg-desktop-portal-kde 6.7.5 and xdg-desktop-portal-gnome 50.0. They were then run with the clicks injected; see [Portal window persistence (automated picker)](#portal-window-persistence-automated-picker).

1. Start the game, then start iwannaread and choose "Pick game window".
2. Go through the picker for your desktop.

**COSMIC: "Share your screen"**
- Open the **Window** tab, click the game and press **Share**.
- There is no "remember" checkbox. The backend always returns restore data when the app asks for `persist_mode=2` (`src/screencast.rs:364-370, 473-477`).
- The token stays valid while the same game window exists: restoring matches the output name and the window's per-instance identifier (`src/screencast.rs:32-70`).
- Closing or restarting the game, restarting the compositor or logging in again brings the dialog back (`:229-246`).

**KDE Plasma: "Share screen with iwannaread"**
- Click the game in the **Windows** section, pressing **Share** if it is shown.
- Leave **"Allow restoring on future sessions"** ticked. It is on by default (`src/ScreenChooserDialog.qml:188-192`); unticking it means no token (`src/screencast.cpp:283-293`).
- Restoring matches the app id plus a similar window title: equal, or differing in less than half of it (`screencast.cpp:79-104, 259-261`). So it usually survives a game restart.
- Two windows with the same app id, such as several Wine windows, could be confused.
- If nothing matches, the dialog comes back (`:367-378`).

**GNOME: "Share Screen"**
- Open the **Window** tab, select the game, keep **"Remember this selection"** ticked and press **Share**.
- The checkbox appears only when the app asks for `persist_mode=2`, and it is on by default (`src/screencastwidget.ui:13-18`).
- Restoring picks the best match on app id and title, and rejects a title that differs by more than half (`src/screencast.c:448`).
- If nothing matches, the dialog comes back (`:669-675`).

After the first pick, every later start passes the saved token and gets the stream back with no dialog. The app must then save the new token from that `Start`.

## Portal window persistence (automated picker)

Date: 2026-10-08. This runs the step above on the real KDE, COSMIC and GNOME backends, with injected clicks in place of the human.

**Answer.**
- All three backends issue a restore token for a `WINDOW` source with `persist_mode=2`.
- All three skip the picker when the same game window is still open and only the portal stack was restarted.
- They differ once the game is relaunched. KDE matches the new window by app id and title, so it restores even after a compositor restart. COSMIC never does: its token names one window instance. GNOME does only when the window resolves to a stable app id through a `.desktop` file; otherwise its id is `window:<N>` and the picker returns.
- A frame of the game came out of the stream in every phase, whether restored or picked again.

| | Token from run 1 | Run 2: portal stack restarted, same window | Run 2: game relaunched, same compositor | Run 2: compositor restarted, game relaunched |
|---|---|---|---|---|
| **KDE**: KWin 6.7.5, xdg-desktop-portal-kde 6.7.5 | yes | **no picker**, frame, 11 ms | **no picker**, frame, 10 ms | **no picker**, frame, 15 ms |
| **COSMIC**: cosmic-comp 1.9.0, xdg-desktop-portal-cosmic 1.9.0 | yes | **no picker**, frame, 10 ms | **picker again**; frame after re-pick | **picker again**; frame after re-pick |
| **GNOME**: gnome-shell 50.4, xdg-desktop-portal-gnome 50.0; game window with no `.desktop` match (app id `window:N`) | yes | **no picker**, frame, 12 ms | **picker again**; frame after re-pick | **picker again**; frame after re-pick |
| **GNOME**, same, game matched to `iwr-stimulus.desktop` | yes | **no picker**, frame, 12 ms | **no picker**, frame, 12 ms | **no picker**, frame, 15 ms |

- The times are the `Start` round trips. With the picker and the injected clicks, run 1 took 2.7 s (KDE), 4.6 s (COSMIC) and 3.1 s (GNOME).
- In every phase:
  - xdg-desktop-portal 1.22.1 returned the token it was given. The frontend log shows `Replacing 'restore_token' with portal-specific data`.
  - The client saved the returned token for the next phase.
- When a run-2 phase showed the picker, the same injected clicks picked the game again, so the next phase still had a token.
- Per-phase rows: [kde](../verification/phase0/capture/portal-persist/kde/kde-matrix.csv), [cosmic](../verification/phase0/capture/portal-persist/cosmic/cosmic-matrix.csv), [gnome](../verification/phase0/capture/portal-persist/gnome/gnome-matrix.csv), [gnome with `.desktop`](../verification/phase0/capture/portal-persist/gnome/gnome-desktopfile-matrix.csv).

### Method

[`spikes/capture/portal-persist/`](../../spikes/capture/portal-persist/) is its own workspace (ashpd 0.13.13).
- [`iwr-portal-window`](../../spikes/capture/portal-persist/src/main.rs) does the following:
  - registers the host app id `io.github.iwannaread.PortalWindow`;
  - calls `CreateSession`, then `SelectSources` with `types=WINDOW`, `persist_mode=2`, the cursor hidden and the saved token, then `Start`;
  - prints the result and saves the new token;
  - pulls three buffers with GStreamer `pipewiresrc` on the fd that `OpenPipeWireRemote` returns.
- It refuses to run outside an `iwr-rt*` runtime dir or on the live bus.

[`scripts/run.sh`](../../spikes/capture/portal-persist/scripts/run.sh) runs four phases per desktop, each with a fresh client:

| Phase | Before it | Token |
|---|---|---|
| `run1` | — | none |
| `run2-portals` | stop and restart PipeWire, WirePlumber, `xdg-permission-store`, the backend and the frontend | from run 1 |
| `run2-relaunch` | the same restart, and the game is closed and relaunched with the same title | from the previous phase |
| `run2-full` | everything stopped, compositor included; the game started in a new compositor | from the previous phase |

The permission store database survives every phase. The portal processes get `XDG_DATA_HOME=<persist-dir>/data`, standing in for the user's home. `scripts/gnome/session.sh` wipes its own data dir on start, so that dir cannot hold it.

[`scripts/portals.sh`](../../spikes/capture/portal-persist/scripts/portals.sh) starts the stack on the session's private bus, with no system bus. It writes a `portals.conf` and `<desktop>-portals.conf` naming the one backend, sets `XDG_CURRENT_DESKTOP` (`KDE`, `COSMIC` or `GNOME`), and disables the WirePlumber hardware monitors and `support.logind`.

Per phase, the run records:
- screenshots before `Start`, of any picker, after each click and after `Start`;
- the compositor's own window list before, during (every 0.5 s) and after `Start`;
- how the compositor identifies the game window;
- the permission store contents.

"No picker" is asserted three ways, all of which must hold:
- `Start` answered before any input was sent;
- the picker is absent from the window list during and after `Start`;
- the screenshot after `Start` is pixel-identical to the one before (0 pixels changed in every run-2 "no picker" phase).

The COSMIC picker is a layer-shell surface that no protocol lists, so on COSMIC the screen diff is the detector: the picker changes 41 476 pixels.

Frame check ([probe JSON](../verification/phase0/capture/portal-persist/kde/kde-run1-frame-probe.json), for example):
- The last non-empty buffer is cropped to its non-black bounding box.
- The check requires a window-sized image (760–840 × 480–560), the game's warm gradient at the top left, and its navy dialogue box at the bottom right.
- All 16 frames passed, and each shows the dialogue line of the launch it came from ("launch 1", "launch 2", "launch 3").

Injected clicks ([`scripts/input.sh`](../../spikes/capture/portal-persist/scripts/input.sh)), at positions read off the first screenshots:

| Desktop | Driver | Clicks |
|---|---|---|
| KDE | `iwr-wl-input` (`org_kde_kwin_fake_input`) | the "Stimulus VN" card, 215 px below the top of the dialog. In single-selection mode one click selects and accepts (`src/PipeWireLayout.qml:79-82`). "Allow restoring on future sessions" is on by default. |
| COSMIC | xdotool on the private Xvfb | the window row at 478,417, then Share at 866,491 |
| GNOME | `scripts/gnome/input.sh` (Mutter virtual pointer) | row 2, then Share. New windows are listed first (`shellintrospect.c:298`), so row 1 is the dialog's own window, "Share Screen". "Remember this selection" is on by default. |

### Why each backend behaves as it does

**KDE: restores across relaunch and compositor restart.**
- **What it saves.** The restore data is the window's app id and title (`xdg-desktop-portal-kde src/screencast.cpp:259-261, 282-292`).
- **How it matches.** On restore it keeps windows with an equal app id and a title within Levenshtein distance of half the saved title (`:79-104`). The restore is valid only if every saved window matched (`:367-375`); otherwise the dialog opens (`:380`).
- **Where the app id comes from.** The stimulus sets no xdg app id, so KWin uses the executable's file name as its resource class (`kwin src/waylandwindow.cpp:162-169`). KWin then publishes the desktop file name or the resource class as the app id (`src/window.cpp:1704-1706`). The stored blob holds `iwr-stimulus` and `Stimulus VN` ([permission store](../verification/phase0/capture/portal-persist/kde/kde-run1-permission-store.txt)), and both are the same after every relaunch.
- **Risks.**
  - Two windows with the same app id and similar titles can be confused.
  - Games that run under one shared executable, such as Wine, look alike.
  - A title that changes by half or more breaks the match.

**COSMIC: restores only while the same window instance lives.**
- **What it saves.** The restore data is the output names and the windows' `ext_foreign_toplevel_handle_v1` identifiers (`xdg-desktop-portal-cosmic src/screencast.rs:26-49`).
- **How it matches.** Restore requires every identifier to exist (`:57-70`); otherwise the dialog opens (`:228-246`).
- **Why a relaunch fails.** The protocol makes identifiers unique per toplevel and forbids reusing them (`ext-foreign-toplevel-list-v1.xml`, event `identifier`). The game had a new identifier on every launch ([identities](../verification/phase0/capture/portal-persist/cosmic/cosmic-summary.txt): `gMr1aW…`, `Ed52BS…`, `LXz5zi…`), so a relaunch or a compositor restart always brings the picker back.
- **The token is issued anyway.**
  - xdg-desktop-portal-cosmic returns no `persist_mode` in its `Start` result (`:473-477`), and the frontend keeps the app's mode (`xdg-desktop-portal src/xdp-session-persistence.c:362-366`).
  - The dialog has no "remember" checkbox.

**GNOME: restores across relaunch only with a stable app id.**
- **What it saves.** The restore data is the window's app id and title (`xdg-desktop-portal-gnome src/screencast.c:139-145`).
- **How it matches.** Restore keeps windows with the exact app id and a title within half its length (`:448-490`); otherwise the dialog opens (`:669-675`).
- **Where the app id comes from.** The app id is gnome-shell's `ShellApp` id (`gnome-shell js/misc/introspect.js:160`). A window that matches no `.desktop` file gets `window:<stable sequence>` (`src/shell-app.c:884`), a per-compositor counter.
- **Relaunched game.** It became `window:3` while the saved id was `window:1`, so the picker returned ([identities](../verification/phase0/capture/portal-persist/gnome/gnome-summary.txt)).
- **After a compositor restart.** The counter starts again and the game is `window:1`. The picker still returned, because the token now held the `window:3` from the re-pick ([permission store](../verification/phase0/capture/portal-persist/gnome/gnome-run2-relaunch-permission-store.txt)). Such an id only matches by accident.
- **Variant with a `.desktop` match** (`IWR_PP_VARIANT=desktop-file`).
  - Setup:
    - The game runs on XWayland.
    - Its X11 window gets `WM_CLASS iwr-stimulus` (set with xdotool after mapping, because the stimulus sets none).
    - gnome-shell sees an `iwr-stimulus.desktop` with `StartupWMClass=iwr-stimulus`.
  - The window then resolves to `iwr-stimulus.desktop` (`src/shell-window-tracker.c:146-200`) in every launch. Restore worked after a relaunch and after a full restart, with no picker.

### What this means for iwannaread

- **Save the token from every `Start` on every desktop.** With `persist_mode=2` the picker is a one-time step only while the backend can match the game window again.
- **KDE: one pick per game.** It survives game and session restarts.
- **COSMIC: the portal picker returns on every game launch.** Use ext-image-copy-capture there, as recommended above: no dialog at all.
- **GNOME: depends on the game.**
  - One pick per game when its window maps to an installed `.desktop` file, through its Wayland app id or X11 `WM_CLASS`/`StartupWMClass`.
  - Otherwise the picker returns on every game launch.
  - Real games were not tested. The UI should say so when the picker reappears.

### Harness findings

- **The harness's KWin cannot screencast.**
  - `scripts/nested/session.sh start kwin` runs the x11-windowed backend on Xvfb. It composites with QPainter, because Xvfb has no DRI3 and so KWin has no render device (`src/backends/x11/x11_windowed_backend.cpp:767-777`).
  - KWin refuses every screencast unless it composites with OpenGL (`src/plugins/screencast/screencastmanager.cpp:43-58`). The picker opens, but sharing fails with "Unsupported compositing type" ([log](../verification/phase0/capture/portal-persist/kde/kde-nested-xvfb-qpainter.txt), [script](../../spikes/capture/portal-persist/scripts/kwin-nested-qpainter.sh)).
  - The KDE run therefore uses [`scripts/kwin-virtual.sh`](../../spikes/capture/portal-persist/scripts/kwin-virtual.sh): `kwin_wayland --virtual`, OpenGL on `renderD128`, a no-op session (`src/main_wayland.cpp:544-553`), and the same private-bus isolation.
  - Screenshots there come from `org.kde.KWin.ScreenShot2.CaptureWorkspace` ([`iwr-kwin-shot`](../../spikes/capture/portal-persist/src/bin/kwin-shot.rs)). The window list comes from a KWin script loaded over the private bus ([`scripts/windows.sh`](../../spikes/capture/portal-persist/scripts/windows.sh)).
- **xdg-desktop-portal-kde needs its own `.desktop` file in KSycoca before KWin starts.** Without it, KWin withholds `zkde_screencast_unstable_v1` and plasma window management from the backend.
- **xdg-desktop-portal-gnome opens no dialogs under the dev shell's `GDK_BACKEND=wayland,x11`.** libgxdp accepts only an unset or exactly `wayland` value (`subprojects/libgxdp/src/gxdp.c:56-71`). Otherwise it logs "exposing settings only" and never provides ScreenCast. `portals.sh` sets `GDK_BACKEND=wayland`.
- **Stream buffers differ per desktop.**
  - KDE: 800×536, the content plus KWin's title bar.
  - COSMIC: 800×496 (advertised 800×532).
  - GNOME: a 1920×1080 buffer with the window in its top-left corner. For a Wayland window that is 800×500 of content; for an X11 window, 800×537 at +25+25, including Mutter's title bar.
  - S5's mapping from frame to window must handle all three.

### Isolation

- Every phase ran an audit while the client still held the session: [`scripts/audit.sh`](../../spikes/capture/portal-persist/scripts/audit.sh), for example [kde run2-full](../verification/phase0/capture/portal-persist/kde/kde-run2-full-isolation-audit.txt). It passed every time.
  - Each process of the session has Unix-socket connections only to its runtime dir, its private bus or X11.
  - No process names a login session.
- **COSMIC warning.** The harness's private `dbus-daemon` inherits the live bus address in its environment, but has no connection to it.
- **Log lines in the host user journal** (`<desktop>-host-journal.txt`).
  - The final KDE and GNOME runs wrote none.
  - The harness's nested cosmic-comp wrote 369 lines in the final COSMIC run: it always adds a journald layer (`cosmic-comp src/logger/mod.rs:32-36`).
  - Earlier runs, before the fixes, also leaked:
    - xdg-desktop-portal-cosmic (its journald layer, `src/main.rs:343`); `portals.sh` now runs it under `bwrap --tmpfs /run/systemd/journal`;
    - KWin and xdg-desktop-portal-kde (Qt logs to the journal without a tty); fixed with `QT_FORCE_STDERR_LOGGING=1`;
    - PipeWire; fixed with `PIPEWIRE_LOG_SYSTEMD=false`.
  - These are log lines only. No bus or display connection reached the live session.

### Evidence

Files are in `docs/verification/phase0/capture/portal-persist/<desktop>/`. Each starts with `kde-`, `cosmic-`, `gnome-` or `gnome-desktopfile-`.

| Files | Shows |
|---|---|
| `NN-run1-before-start.png`, `NN-run1-picker.png`, `NN-run1-after-click-*.png` | the picker and each injected click. KDE: [picker](../verification/phase0/capture/portal-persist/kde/kde-02-run1-picker.png). COSMIC: [picker](../verification/phase0/capture/portal-persist/cosmic/cosmic-02-run1-picker.png), [row selected](../verification/phase0/capture/portal-persist/cosmic/cosmic-03-run1-after-click-row.png). GNOME: [picker](../verification/phase0/capture/portal-persist/gnome/gnome-02-run1-picker.png), [row selected](../verification/phase0/capture/portal-persist/gnome/gnome-03-run1-after-click-row.png) |
| `NN-<phase>-frame.png`, `<phase>-frame-probe.json` | the frame from the portal stream and its probe. Run 1: [KDE](../verification/phase0/capture/portal-persist/kde/kde-04-run1-frame.png), [COSMIC](../verification/phase0/capture/portal-persist/cosmic/cosmic-05-run1-frame.png), [GNOME](../verification/phase0/capture/portal-persist/gnome/gnome-05-run1-frame.png). After a full restart: [KDE](../verification/phase0/capture/portal-persist/kde/kde-13-run2-full-frame.png), [GNOME with `.desktop`](../verification/phase0/capture/portal-persist/gnome/gnome-desktopfile-14-run2-full-frame.png) |
| `NN-run2-*-after-start.png`, `run2-*-windows-*.json` | no picker after `Start`. KDE: [same window](../verification/phase0/capture/portal-persist/kde/kde-06-run2-portals-after-start.png), [full restart](../verification/phase0/capture/portal-persist/kde/kde-12-run2-full-after-start.png). COSMIC: [same window](../verification/phase0/capture/portal-persist/cosmic/cosmic-07-run2-portals-after-start.png). GNOME: [same window](../verification/phase0/capture/portal-persist/gnome/gnome-07-run2-portals-after-start.png), [`.desktop`, full restart](../verification/phase0/capture/portal-persist/gnome/gnome-desktopfile-13-run2-full-after-start.png) |
| `NN-run2-*-picker.png` | the picker coming back. COSMIC: [relaunch](../verification/phase0/capture/portal-persist/cosmic/cosmic-10-run2-relaunch-picker.png), [full restart](../verification/phase0/capture/portal-persist/cosmic/cosmic-15-run2-full-picker.png). GNOME: [relaunch](../verification/phase0/capture/portal-persist/gnome/gnome-10-run2-relaunch-picker.png), [full restart](../verification/phase0/capture/portal-persist/gnome/gnome-15-run2-full-picker.png) |
| `<phase>-start.json`, `<phase>-client.log` | tokens in and out, `Start` timing, streams |
| `<phase>-permission-store.txt`, `<phase>-game-identity.json` | the stored restore data, and the window identity the backend matches on |
| `summary.txt`, `matrix.csv`, `backend.log`, `frontend.log`, `portal-stack.txt`, `host-journal.txt`, `<phase>-isolation-audit.txt` | the run log, the backend and frontend logs with per-phase markers, store paths, and isolation |

### Reproduce

From the repo root, one at a time (about 2 minutes each):

```sh
(cd spikes/capture/portal-persist && nix develop ../../.. -c cargo build --release)
nix develop -c cargo build --workspace                       # iwr-stimulus, iwr-wl-input
nix develop -c spikes/capture/portal-persist/scripts/run.sh kde 140
nix develop -c spikes/capture/portal-persist/scripts/run.sh cosmic 142
nix develop .#gnome -c spikes/capture/portal-persist/scripts/run.sh gnome 144
IWR_PP_VARIANT=desktop-file nix develop .#gnome -c spikes/capture/portal-persist/scripts/run.sh gnome 146
nix develop -c spikes/capture/portal-persist/scripts/kwin-nested-qpainter.sh 141
```

### Not covered

- Real games, Wine/Proton windows, and games whose title changes.
- Real DRM sessions: everything ran nested or headless.
- Multiple outputs, and more than one window with the same app id.
- The "Allow restoring" (KDE) or "Remember this selection" (GNOME) box unticked. The source says no token is issued then; this was not run.

## Recommendation

1. **COSMIC, sway, and other compositors that offer `ext-image-copy-capture` with toplevel sources:**
   - Capture the game with ext-image-copy-capture. There is no dialog, the overlay is excluded, and the damage is exact.
   - Pace capture ourselves on COSMIC, which does not wait for damage.
   - Use only the monotonic timestamps of damaged frames.
   - Check the globals at startup. Fall back to the portal when they are missing.
2. **niri, KWin, Hyprland and GNOME:**
   - Use a portal `WINDOW` stream with `persist_mode=2`.
   - The user picks the game once, following the steps above.
3. **Portal monitor stream with a token:** a no-dialog option on wlroots compositors after the first run, but it is a monitor frame, so the overlay must be masked (see the report's masking section).
4. **The ROADMAP item is verified** for KDE, COSMIC and GNOME with the picker clicked by injected input (results in the automated-picker section). Persistence across a game relaunch holds on KDE, on GNOME with a `.desktop` match, and not on COSMIC, which uses dialog-free toplevel capture instead.

## Reproduce

From the repo root:

```sh
nix develop -c bash -c 'cargo build --release --manifest-path spikes/geometry/Cargo.toml &&
  cargo build --release --manifest-path spikes/capture/Cargo.toml'
for p in cosmic:124 sway:125 niri:126 kwin:127; do
  nix develop -c spikes/capture/scripts/run-toplevel.sh ${p%%:*} ${p##*:}
done
nix develop -c spikes/capture/portal/scripts/run.sh docs/verification/phase0/capture/portal   # ~3 min, display 128
```

## Not covered

- Fractional scaling and HiDPI buffers.
- Multiple outputs.
- dmabuf capture: shm was used throughout.
- Real DRM backends: COSMIC was nested on winit and sway was headless.
- A minimised or occluded game window, and what COSMIC and sway send then.
