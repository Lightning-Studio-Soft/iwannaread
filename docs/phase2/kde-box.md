# KDE: the setup's box and in-place blocks land on the game under the portal

Phase 2, 2026-12-03, branch `lane/kde-box`. Evidence: [`docs/verification/phase2/kde-box/`](../verification/phase2/kde-box/). Rule: agent-notes/capture.md "Window geometry".

## The bug

In the KDE first run ([`setup.md`](setup.md)), the suggested box sat at the screen's left edge, not over the game at 80,50. The text read was still right.

**The cause.** The geometry chain was never asked.
- `PortalCapture` measures a window stream only for a `WindowQuery`. The pipeline passes `None` for a window picked in the portal's dialog (`WindowTarget::Any`), so `FrameGeometryTracker::geometry_for` returned `None` and never queried. The old run's `geometry_queries` is 0.
- The pipeline then took the frame to be at 0,0 (`geometry_or_default`) and sent `GameRect` 0,0. The setup's area step opened its picker there at once.
- Even when asked, KWin's provider could not have matched. The portal names no window: KDE's window streams carry only `source_type`, no id, position or size.
- It would also have answered with the wrong rectangle. KWin's window screencast shows the window's `frameGeometry`, title bar included, at its `targetScale` (KWin 6.7.5 `windowscreencastsource.cpp`: `textureSize`, `boundingRect`). The provider returned `clientGeometry`. The old run's frames were 1120×728 for a 1120×700 client.

## The fix

- **What the stream says** (`linux/pw.rs`). The PipeWire thread binds the target node and reads `media.name`. KWin names it `kwin-screencast-<desktop file name>` (`screencastmanager.cpp:67`, `screencaststream.cpp:413`). `node.name` is only `.kwin_wayland-wrapped`. `PwStream::wait_details` waits up to 1 s, at the stream's start only, for the name and size.
- **A picked window** (`geometry/mod.rs`). A new `WindowQuery::picked` flag. `picked_window_query(node name, frame size)` builds a query with the app id hint (empty for an app without a desktop file, like the test game) and the size. `PortalCapture` uses it for window streams when the caller named no window.
- **KWin** (`linux/geometry/kwin.rs`, `find`):
  - A picked window is the one window whose frame or client size × its output's `devicePixelRatio` is the frame's size, within 1 px.
  - When a window has the hint's app id, only that app's windows count.
  - If several fit, the answer is none, not even the active window (after the dialog closes any window may be active).
  - The content rect is the frame geometry when the frame's size fits it, else the client geometry. Named queries keep their old matching.
  - XWayland declines picks: X11 coordinates leave out the compositor's title bar.
- **No place, no drawing** (`pipeline/src/capture.rs`). The pipeline sends nothing about a window frame without geometry: no `GameRect`, `SetArea`, `SourceRect` or detected boxes (`ocr.rs`). Subtitles still read the preset's region of the frame; an area is not read. If no place arrives within `PLACE_WITHIN` (2 s, checked on frames and ticks), the overlay gets `Command::GameUnplaced { message }`. A later place sends `GameRect` again. The frame path never waits: the geometry thread answers as before.
- **The overlay** (`overlay/setup_flow.rs` `game_unplaced`). It skips the setup's area step, drops any area (the chosen display stays for later; the effective display is the subtitle bar), and shows the message as the badge. It refuses the picker, showing the message again. `ctl status` has `unplaced`; `ctl game-unplaced MSG` sends the command by hand. The message: "Your desktop does not say where the game's window is, so translations show in this bar instead of over the game."

## Tests

- `nix develop -c cargo test -p iwr-capture --lib kwin`, 4 tests on the script's JSON:
  - `a_window_picked_in_the_portal_is_found_by_its_node_name_and_frame_size` (and by size alone, and by the hint with no frame yet);
  - `a_picked_window_at_200_percent_fits_its_frame_times_the_scale`;
  - `a_picked_window_is_never_guessed` (no fit, two fits, two of one app, minimized);
  - `a_named_window_keeps_its_client_area_unless_the_frame_shows_more`.
- `IWR_REQUIRE_MODELS=1 … cargo test -p iwr-pipeline --test fake_capture`:
  - `nothing_is_placed_before_the_window_geometry_and_the_area_lands_on_the_window` replaces `an_area_placed_before_the_window_geometry_follows_it_once_known`, which asserted the 0,0 placement;
  - `a_window_that_cannot_be_placed_draws_nothing_over_the_screen_and_says_so`.
- Both pipeline tests fail on the old pipeline code ([`pipeline-tests-on-old-code.txt`](../verification/phase2/kde-box/pipeline-tests-on-old-code.txt)). The first gets `GameRect` (0,0) before (200,100). The second times out waiting for `GameUnplaced`.

## Live: the KDE Plasma VM

The VM's `/repo` pointed at the worktree (agent-notes/machines.md "KDE Plasma VM"); KWin 6.7.5, Virtual-1 1280×800 at 100 %. Each run:

```sh
scripts/vm/kde/run.sh ssh 'IWR_FR_WINDOW=<state> IWR_LIVE_STATE=/tmp/fr-state bash /repo/scripts/e2e/first-run.sh kde 0 /tmp/fr-out <preset>'
python3 docs/verification/phase2/kde-box/probe.py <run dir> <tag>   # with Pillow
```

`first-run.sh` gained these:
- `IWR_FR_WINDOW` (kde): `windowed`, `maximized`, `fullscreen`, or `twins` (a second window of the same app and size).
- `game_placed_by_kwin`: the pipeline's first `geometry` is KWin's frame within 1 px, from `kwin-script` or `fullscreen`.
- `suggested_box_on_the_game_window` and `suggested_box_holds_the_line`: the box lies on the window and holds the start of the game's line, as the game logged it. These checks run on every session.
- `blocks_over_the_line` (in-place presets): every block lies on the window, and one overlaps the line.
- The twins checks.

`probe.py` checks the pixels:
- The picker's blue frame is drawn at the selection's left and top edges.
- The selection lies on KWin's frame.
- No frame is drawn at the screen's left edge, unless the game starts there.
- Inside each block, the picture differs from the game before it (a mean absolute difference over 8).
- In the twins run, no picker frame shows anywhere above the panel.

| Run | Preset, window | Checks | Placed as | Probe | First line (less screenshots) |
|---|---|---|---|---|---|
| [`vn-windowed`](../verification/phase2/kde-box/vn-windowed/) | visual novel, windowed at 80,50 | 19/19 | `kwin-script` 80,50,1120,728 | box pass | 41.8 s |
| [`game-windowed`](../verification/phase2/kde-box/game-windowed/) | game (in place), windowed | 20/20 | `kwin-script` 80,50,1120,728 | box, blocks pass (diff 35.9) | 41.9 s |
| [`game-maximized`](../verification/phase2/kde-box/game-maximized/) | game, maximized | 20/20 | `kwin-script` 0,0,1280,754 | box, blocks pass (36.7) | 41.4 s |
| [`game-fullscreen`](../verification/phase2/kde-box/game-fullscreen/) | game, fullscreen | 20/20 | `fullscreen` 0,0,1280,800 | box, blocks pass (36.6) | 40.3 s |
| [`vn-twins`](../verification/phase2/kde-box/vn-twins/) | visual novel, two same-size windows | 18/18 | unplaced after 2 s | no frame drawn (0 px) | 42.0 s |

The old run's screenshot fails the same probe: its selection starts at x 0, off the game's frame ([`old-run/probe.json`](../verification/phase2/kde-box/old-run/probe.json); the old run did not record the window list, so `windows-before.json` there is the frame its script set). Guest load 0.2–2.8; host load 9–29 (`host-loadavg.txt`).

The game has no desktop file, so KWin named every node `kwin-screencast-` with no app id. The size alone found the window ([`vn-windowed/…-portal-pick.json`](../verification/phase2/kde-box/vn-windowed/kde-visual-novel-windowed-portal-pick.json)). With the twin, two windows fit and nothing was guessed.

The screenshots, each looked at:
- [`vn-windowed/…-07-suggested-box.png`](../verification/phase2/kde-box/vn-windowed/kde-visual-novel-windowed-07-suggested-box.png): the box (1120×277) runs from the game's left edge at x 80 over its dialogue box, the picker bar above it. Before: [`kde-visual-novel-07`](../verification/phase2/setup/first-run/kde-visual-novel-07-suggested-box.png), at x 0.
- [`game-windowed/…-08-first-translation.png`](../verification/phase2/kde-box/game-windowed/kde-game-windowed-08-first-translation.png): "A whistle sounded long in the harbor town at dusk." drawn in place over the Japanese line in the game's text box.
- [`game-maximized/…-08`](../verification/phase2/kde-box/game-maximized/kde-game-maximized-08-first-translation.png) and [`game-fullscreen/…-08`](../verification/phase2/kde-box/game-fullscreen/kde-game-fullscreen-08-first-translation.png): the same, over the line of the maximized (title bar kept) and fullscreen game.
- [`vn-twins/…-06-portal-dialog.png`](../verification/phase2/kde-box/vn-twins/kde-visual-novel-twins-06-portal-dialog.png): KDE's dialog with both windows; the left one, the game, was clicked.
- [`vn-twins/…-07-cannot-place.png`](../verification/phase2/kde-box/vn-twins/kde-visual-novel-twins-07-cannot-place.png): no box. The subtitle bar has the notice in red above the translated line.

## Not shown

- **A HiDPI output live.** Scale 2 is covered by `a_picked_window_at_200_percent_fits_its_frame_times_the_scale` only.
- **Fedora KDE (the real-card PC)** and an X11 game under KDE's portal. XWayland declines picks, so KWin's answer is the one used.
- **GNOME and other portal desktops.** They have no provider for picks. A windowed game there now falls back to the subtitle bar with the notice; before, it was drawn at 0,0. A fullscreen game on one output was still placed by the chain's fullscreen check; it now needs the output's exact pixels (docs/phase2/followups.md).
- **The mirror fallback.** Built since: the bar keeps a note and offers "Translated copy" (docs/phase2/followups.md).
