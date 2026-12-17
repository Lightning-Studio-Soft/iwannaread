# Window geometry: correct and off the frame path

Phase 2, 2026-12-02, branch `lane/capture`. Code: commit `cca9b5d4` (on `50bb0e1a`). The rule is in agent-notes/capture.md "Window geometry". This report covers the evidence. No `iwr-pipeline` API changed.

## What changed

- **Order.** The compositor's IPC is asked first (COSMIC, sway, KWin, Hyprland, niri), then XWayland, then image search. Fullscreen-by-size (`geometry/fullscreen.rs`) only checks the answer. A source that knows the window is not fullscreen wins, whatever the frame's size. On the old head, XWayland's guess came before the IPC.
- **XWayland** (`linux/geometry/xwayland.rs`):
  - X coordinates are converted to logical units, through the same-named RandR monitor and Wayland output, or by one factor. They are physical pixels where X11 apps scale themselves (KWin).
  - Fullscreen means `_NET_WM_STATE_FULLSCREEN`, or the converted rectangle covers its output (position and size, not size alone).
- **Rotation.** The fullscreen check turns an output's mode to its logical orientation, so a portrait output's frame matches.
- **Threading.** A background thread per capture session measures; frame delivery reads the latest answer and never waits (`geometry/resolver.rs`). `measured_at` is the time the query started. Setup waits up to 1 s for the first answer.
- **Hotplug.** One `OutputSet` (`linux/geometry/outputs.rs`) binds added `wl_output` globals and drops removed ones, for `OutputTracker` and for COSMIC.
- **COSMIC.**
  - A window on several outputs takes the output holding most of it, and that output's scale.
  - Waits are bounded (sync with a 1 s timeout), not unbounded roundtrips.
- **KWin.** D-Bus calls time out after 2 s.

## Unit tests

`nix develop -c cargo test -p iwr-capture`: 103 lib tests pass. `geometry::chain_tests` uses mocks that answer like the real providers:

| Test | Shows |
|---|---|
| `chain_compositor_state_outranks_xwaylands_guess_for_a_game_windowed_at_desktop_resolution` | 1920×1080 Wine game under a title bar on a 1920×1080 monitor stays windowed |
| `chain_kwin_outranks_xwayland_pixel_coordinates_for_a_fullscreen_x11_game_at_200` | fullscreen X11 game on a 4K output at 200 %: logical rect, scale 2.0 |
| `chain_fullscreen_on_a_portrait_output_matches_the_rotated_mode` | portrait 4K at 200 %: scale 2.0 |
| `tracker_frame_path_never_waits_for_a_slow_provider` | a provider taking 800 ms: every `geometry_for` returns in < 50 ms; the answer arrives later, stamped when measured |

All four failed on `50bb0e1a`: [`head-tests.txt`](../verification/phase2/geometry/head-tests.txt). The run used the new test file plus a shim giving `assemble` the head's order. Further tests:

- `linux::geometry::xwayland::tests`: X pixels converted, compositor-scaled apps left alone, a desktop-sized window under a title bar not fullscreen.
- `cosmic::tests::a_window_across_two_outputs_is_on_the_one_holding_most_of_it`.
- `outputs::tests::removed_and_undescribed_outputs_are_not_listed`.
- `resolver::tests`.

## Live: nested headless sway (display 254)

```sh
nix develop -c cargo build -p iwr-capture-probe -p iwr-stimulus
TMPDIR=$PWD/.cache/tmp nix develop -c bash -c 'd=docs/verification/phase2/geometry;
  bash $d/sway-live.sh 254 $d/sway && bash $d/locate-logical.sh $d/sway && bash $d/check.sh $d/sway'
```

The script (`sway-live.sh`) runs one sway session:

- HEADLESS-1 1280×800 at scale 1, then scale 2.
- A second output plugged in at run time with `create_output` (HEADLESS-2 1920×1080 at 640,0, scale 1), then unplugged.
- The game is `iwr-stimulus`.
- "Desktop-size" phases use a second game mapped at the output's size and moved under its title bar.
- The `hidpi` phases use foot, which renders at the output's scale.

For each phase the script records sway's `get_tree` content rectangle, a `grim` screenshot of the output, and a fresh `iwr-capture-probe window` session's `Frame::geometry`. Then:

- `locate-logical.sh` finds the captured frame in the screenshot (NCC). The match is plain, in output pixels, or in logical units: the screenshot scaled by 1/scale, the frame cropped to the part on that output.
- `check.sh` asserts per phase that:
  - the content equals sway's;
  - the origin equals the screenshot match where its score is ≥ 0.9;
  - the scale equals frame pixels ÷ logical size;
  - the output and the fullscreen flag equal sway's.

Results ([`sway/results.json`](../verification/phase2/geometry/sway/results.json)): **14/14 pass**. Rectangles are global logical x,y,w,h.

| # | Phase | Output | sway content | `Frame::geometry` content | Scale | Frame | Provider | Fullscreen | Screenshot | |
|---|---|---|---|---|---|---|---|---|---|---|
| 1 | `s1-windowed` | HEADLESS-1 ×1.0 | 102,105,800,500 | 102,105,800,500 | 1.0 | 800×500 | `sway-ipc` | false | plain | pass |
| 2 | `s1-fullscreen` | HEADLESS-1 ×1.0 | 0,0,1280,800 | 0,0,1280,800 | 1.0 | 1280×800 | `fullscreen` | true | plain | pass |
| 3 | `s1-desktop-size-windowed` | HEADLESS-1 ×1.0 | 2,25,1280,800 | 2,25,1280,800 | 1.0 | 1280×800 | `sway-ipc` | false | logical | pass |
| 4 | `s2-windowed` | HEADLESS-1 ×2.0 | 52,65,400,250 | 52,65,400,250 | 1.0 | 400×250 | `sway-ipc` | false | none* | pass |
| 5 | `s2-fullscreen` | HEADLESS-1 ×2.0 | 0,0,640,400 | 0,0,640,400 | 1.0 | 640×400 | `fullscreen` | true | logical | pass |
| 6 | `s2-desktop-size-windowed` | HEADLESS-1 ×2.0 | 2,25,640,400 | 2,25,640,400 | 1.0 | 640×400 | `sway-ipc` | false | logical | pass |
| 7 | `s2-hidpi-windowed` | HEADLESS-1 ×2.0 | 52,65,400,250 | 52,65,400,250 | 1.0 | 400×250 | `sway-ipc` | false | logical | pass |
| 8 | `s2-hidpi-fullscreen` | HEADLESS-1 ×2.0 | 0,0,640,400 | 0,0,640,400 | 1.0 | 640×400 | `fullscreen` | true | logical | pass |
| 9 | `s2-hidpi-desktop-size-windowed` | HEADLESS-1 ×2.0 | 2,25,876,523 | 2,25,876,523 | 1.0 | 876×523 | `sway-ipc` | false | logical | pass |
| 10 | `two-windowed-on-scale1` | HEADLESS-2 ×1.0 | 842,175,800,500 | 842,175,800,500 | 1.0 | 800×500 | `sway-ipc` | false | plain | pass |
| 11 | `two-fullscreen-on-scale1` | HEADLESS-2 ×1.0 | 640,0,1920,1080 | 640,0,1920,1080 | 1.0 | 1920×1080 | `fullscreen` | true | plain | pass |
| 12 | `two-across-outputs` | HEADLESS-2 ×1.0 | 342,85,800,300 | 342,85,800,300 | 1.0 | 800×300 | `sway-ipc` | false | logical | pass |
| 13 | `two-windowed-on-scale2` | HEADLESS-1 ×2.0 | 262,100,400,250 | 262,100,400,250 | 1.0 | 400×250 | `sway-ipc` | false | logical | pass |
| 14 | `unplugged-windowed-on-scale2` | HEADLESS-1 ×2.0 | 122,115,400,250 | 122,115,400,250 | 1.0 | 400×250 | `sway-ipc` | false | logical | pass |

\* Phase 4: the logical match lands on the same origin, 52,65, with score 0.85, below the 0.9 bar. The game animates between the screenshot and the frame. In an earlier identical run it scored 0.96.

Screenshots I looked at:

- [`03-…-screen.png`](../verification/phase2/geometry/sway/03-s1-desktop-size-windowed-screen.png): the desktop-size game under its title bar, content from y=25. It is reported `sway-ipc`, not fullscreen, although its frame is the output's 1280×800.
- [`12-…-screen.png`](../verification/phase2/geometry/sway/12-two-across-outputs-screen.png): HEADLESS-2 holds the right 502 px of the window at x 0 (logical 640), y 85.
- [`04-…-screen.png`](../verification/phase2/geometry/sway/04-s2-windowed-screen.png): the game at 2× on the scale-2 output.
- [`07-…-screen.png`](../verification/phase2/geometry/sway/07-s2-hidpi-windowed-screen.png) and its [frame](../verification/phase2/geometry/sway/07-s2-hidpi-windowed-frame.png): foot drawn at 2× (a blank terminal and its cursor), its captured frame 400×250. Foot is an almost blank terminal, so its screenshot matches are weak evidence; sway's rectangle is the reference there.

**The long session** ([`sway/long.jsonl`](../verification/phase2/geometry/sway/long.jsonl), [`long-checked.json`](../verification/phase2/geometry/sway/long-checked.json)) was one capture session following the first game through all its phases:

- 1,296 frames, every one with a geometry, 725 geometry queries, no errors.
- Each of its 9 phases appears in order, with sway's rectangle and fullscreen state. That includes the move onto the hot-plugged HEADLESS-2 (row 436) and the window back on HEADLESS-1 after the unplug (row 779).
- The largest `age_ms`, between `measured_at` and frame delivery, was 276 ms. Load averages: [start](../verification/phase2/geometry/sway/loadavg-start.txt) 176.09, [end](../verification/phase2/geometry/sway/loadavg-end.txt) 73.89.

## Live: nested COSMIC (display 255)

`TMPDIR=$PWD/.cache/tmp nix develop -c bash docs/verification/phase2/geometry/cosmic-live.sh 255 docs/verification/phase2/geometry/cosmic`, on one WINIT-0 output, 1280×800 at scale 1. Results: [`cosmic/results.json`](../verification/phase2/geometry/cosmic/results.json), 3/3 pass.

| Phase | Screenshot match (NCC) | `Frame::geometry` content | Provider | Fullscreen |
|---|---|---|---|---|
| windowed | 240,136 (0.985) | 240,136,800,496 | `cosmic-toplevel-info` | false |
| dragged | 240,136 (0.985) | 240,136,800,496 | `cosmic-toplevel-info` | false |
| fullscreen (new game) | 0,0 (0.987) | 0,0,1280,800 | `fullscreen` | true |

- [`01-windowed-screen.png`](../verification/phase2/geometry/cosmic/01-windowed-screen.png), which I looked at, shows the content under COSMIC's 36 px header from y=136.
- **The drag did not move the window.** The xdotool drag on the Xvfb under the nested compositor had no effect, so "dragged" only repeats "windowed".
- The long session (211 frames, all with geometry, largest age 270 ms) followed only the first game. The fullscreen phase starts a new one.
- Load: 206.09 at the start, 189.07 at the end.

## Live runs added on `lane/geometry-live` (2026-12-02)

Common to the sway and Hyprland runs: `iwr-capture-probe window` gives `Frame::geometry`, `grim` the screenshot, and NCC (`locate`, `locate-logical.sh`) finds the captured frame in it. `map-check.sh` maps a box over the lower half of the last frame (the dialogue) through `Frame::to_logical` and finds the frame's pixels of that box at the mapped place in the screenshot. `check.sh` writes `results.json`. Every screenshot named below was looked at.

### Why sway "started no XWayland"

It had. sway starts XWayland lazily, and `session-xw.sh` looked for it with `tr '\0' '\n' </proc/$pid/environ | grep -q` under `pipefail`: `grep -q` exits at the match, `tr` dies of SIGPIPE on a dev-shell-sized environment, and the match counted as a failure. It now uses `grep -qxz`. Second trap: an X11 window mapped before sway's XWM is up is never managed, so the scripts wait for root `_NET_SUPPORTING_WM_CHECK` (`xwayland_ready` in `sway-lib.sh`).

### Live: XWayland on nested sway (display 260)

`bash docs/verification/phase2/geometry/sway-x11-live.sh 260 docs/verification/phase2/geometry/sway-x11`: the X11 test game (`spikes/geometry` `x11-game`) on HEADLESS-1, 1280×800. [`sway-x11/results.json`](../verification/phase2/geometry/sway-x11/results.json): 4/4 pass.

| Phase | `Frame::geometry` content | Provider | Fullscreen | Screenshot (NCC, physical px) |
|---|---|---|---|---|
| scale 1 windowed | 102,105,800,500 | `sway-ipc` | false | 102,105 (1.000) |
| scale 1 fullscreen | 0,0,1280,800 | `fullscreen` | true | 0,0 (1.000) |
| scale 2 windowed | 52,65,400,250 | `sway-ipc` | false | 52,65 (0.9998) on the screenshot scaled to logical size |
| scale 2 fullscreen | 0,0,640,400 | `fullscreen` | true | 0,0 (0.9993) on the screenshot scaled to logical size |

XWayland alone (`--provider xwayland`) gives sway's rectangle in every phase (`xwayland_alone_matches_sway`). At scale 2 sway scales the X11 client itself, so the frame is logical-size and the scale 1.0. Screenshots: [`01`](../verification/phase2/geometry/sway-x11/01-x11-s1-windowed-screen.png), [`03`](../verification/phase2/geometry/sway-x11/03-x11-s2-windowed-screen.png), [`04`](../verification/phase2/geometry/sway-x11/04-x11-s2-fullscreen-screen.png).

### Live: rotated outputs on nested sway (display 261)

`bash docs/verification/phase2/geometry/sway-rotated-live.sh 261 docs/verification/phase2/geometry/sway-rotated`. [`sway-rotated/results.json`](../verification/phase2/geometry/sway-rotated/results.json): 8/8 pass, `to_logical_lands_on_the_box` true in each (for example phase 1: the box's pixels found at 139,525, expected 139,525, score 1.0).

| Phase | Output | Content | Provider | Fullscreen | NCC |
|---|---|---|---|---|---|
| rot90 windowed | HEADLESS-1 1280×800, transform 90 | 102,325,600,400 | `sway-ipc` | false | 102,325 (0.960) |
| rot90 fullscreen | same | 0,0,800,1280 | `fullscreen` | true | 0,0 (0.995) |
| rot270 windowed | transform 270 | 102,325,600,400 | `sway-ipc` | false | 102,325 (0.980) |
| rot270 fullscreen | same | 0,0,800,1280 | `fullscreen` | true | 0,0 (0.995) |
| rot270 X11 windowed | same | 152,625,500,300 | `sway-ipc` | false | 152,625 (1.000) |
| rot270 X11 fullscreen | same | 0,0,800,1280 | `fullscreen` | true | 0,0 (1.000) |
| second output windowed | HEADLESS-2 1920×1080 at 1280,0, transform 90 | 1502,725,600,400 | `sway-ipc` | false | 222,725 on that output (0.990) |
| second output fullscreen | same | 1280,0,1080,1920 | `fullscreen` | true | 0,0 on that output (0.995) |

Screenshots: [`01`](../verification/phase2/geometry/sway-rotated/01-rot90-windowed-screen.png), [`02`](../verification/phase2/geometry/sway-rotated/02-rot90-fullscreen-screen.png), [`05`](../verification/phase2/geometry/sway-rotated/05-rot270-x11-windowed-screen.png), [`07`](../verification/phase2/geometry/sway-rotated/07-two-rot90-windowed-screen.png).

### Live: a move is seen at once (display 262)

`bash docs/verification/phase2/geometry/sway-events-live.sh 262 docs/verification/phase2/geometry/sway-events`. Two capture sessions with the cadence set to 5 s (`--geometry-interval-ms 5000`), so only an event explains an earlier update. [`events-checked.json`](../verification/phase2/geometry/sway-events/events-checked.json) gives, per move, the first frame carrying sway's new rectangle:

| Move | Event | Seen after (ms) |
|---|---|---|
| X11 game, `move absolute position` ×6 | XWayland ConfigureNotify | 9.7, 22, 16.3, 7.6, 10.8, 35.4 |
| tiled Wayland game swapped with its neighbour ×6 | sway IPC `window` (`move`) | 5.2, 7.7, 11.4, 5.6, 16, 14.8 |
| control: floating, `move absolute position` | none (sway sends none) | 3585 (the cadence) |

All moves moved (`all_moved`). Load is in `moves.jsonl`. sway 1.12 sends no window event for a floating move (`move position`, floating `move <direction>`, a drag) or a resize (`sway/commands/move.c`): those are seen at the 250 ms cadence. Unit test: `sway::tests::a_window_event_wakes_the_thread_well_before_the_cadence` (a fake sway socket, 10 s cadence: a quiet move is not seen within 300 ms, one with an event in under 100 ms). With `event_fds` returning nothing it fails ([`events-test-without-fds.txt`](../verification/phase2/geometry/events-test-without-fds.txt)). Frame path: unchanged, the event only wakes `iwr-geometry`. Providers the chain did not ask drain their events (`drain_events`; `chain_drains_the_events_of_the_providers_it_did_not_ask`).

### Live: nested Hyprland, unrotated and turned 90° (display 263)

`bash docs/verification/phase2/geometry/hyprland-live.sh 263 docs/verification/phase2/geometry/hyprland` on Hyprland 0.56.2, WAYLAND-1 1280×800. [`hyprland/results.json`](../verification/phase2/geometry/hyprland/results.json): 8/8 pass.

| Phase | Content | Provider | Fullscreen | NCC |
|---|---|---|---|---|
| transform 0, windowed / fullscreen | 100,300,600,400 / 0,0,1280,800 | `hyprctl` / `fullscreen` | false / true | 100,300 (0.915) / 0,0 (0.992) |
| transform 0, X11 windowed / fullscreen | 150,120,500,300 / 0,0,1280,800 | `hyprctl` / `fullscreen` | false / true | 1.000 / 1.000 |
| transform 1, windowed / fullscreen | 100,300,600,400 / 0,0,800,1280 | `hyprctl` / `fullscreen` | false / true | 100,300 (0.901) / 0,0 (0.995) |
| transform 1, X11 windowed / fullscreen | 150,120,500,300 / 0,0,800,1280 | `hyprctl` / `fullscreen` | false / true | 1.000 / 1.000 |

The fix: `j/monitors` gives the mode unrotated (1280×800 with `transform` 1, [`monitors-transform-1.json`](../verification/phase2/geometry/hyprland/monitors-transform-1.json)), so the old `output_rect` was 1280×800 on an 800×1280 output. `monitor_rect` swaps for odd transforms, then divides by the scale. Tests on the recorded JSON (`linux/geometry/testdata/`): `hyprland::tests::*`, all three failing without the swap ([`hyprland-tests-without-the-fix.txt`](../verification/phase2/geometry/hyprland-tests-without-the-fix.txt)). Screenshots: [`05`](../verification/phase2/geometry/hyprland/05-t1-windowed-screen.png), [`08`](../verification/phase2/geometry/hyprland/08-t1-x11-fullscreen-screen.png).

### Live: KWin in the KDE VM

`nix develop -c bash docs/verification/phase2/geometry/kwin-vm.sh <main checkout> docs/verification/phase2/geometry/kwin`, Plasma 6 in the KDE VM (agent-notes/machines.md "KDE Plasma VM"), output Virtual-1 1280×800. KWin gives apps no window capture (only the portal and its picker), so each phase asks the chain directly with the frame size a window capture would deliver (`iwr-capture-probe geometry --frame-size`: the input `Frame::geometry` is built from). References: KWin's own `clientGeometry` and `fullScreen` (a KWin script), and a spectacle screenshot. [`kwin/phases.json`](../verification/phase2/geometry/kwin/phases.json):

| Phase | Frame | KWin client | Chain | Provider | Fullscreen | Screenshot check |
|---|---|---|---|---|---|---|
| scale 1 windowed | 600×400 | 100,328,600,400 | same | `kwin-script` | false | red corner marker at 104,332, not at 96,332 |
| scale 1 fullscreen | 1280×800 | 0,0,1280,800 | same | `fullscreen` | true | marker at 4,4 |
| scale 1 X11 windowed | 500×300 | 300,128,500,300 | same; XWayland alone same | `kwin-script` | false | NCC 300,128 (1.000) |
| scale 1 X11 fullscreen | 1280×800 | 0,0,1280,800 | same; XWayland alone same, fullscreen | `fullscreen` | true | NCC 0,0 (1.000) |
| scale 2 windowed | 1200×652 | 20,58,600,326 | same | `kwin-script` | false | marker at 48,124 px, not at 32,124 |
| scale 2 fullscreen | 1280×800 | 0,0,640,400 | same | `fullscreen` | true | marker at 8,8 px |
| scale 2 X11 windowed | 1000×600 | 40,68,500,300 | same; XWayland alone same | `kwin-script` | false | NCC 80,136 px = 2 × 40,68 (0.505, see below) |
| scale 2 X11 fullscreen | 1280×800 | 0,0,640,400 | same; XWayland alone same, fullscreen | `fullscreen` | true | NCC 0,0 (1.000) |

- At 200 % X11 apps scale themselves (Plasma's default), so the X11 game's window is 1000×600 X pixels; XWayland alone converts it to KWin's logical 40,68,500,300.
- [`07-s2-x11-windowed-screen.png`](../verification/phase2/geometry/kwin/07-s2-x11-windowed-screen.png): the content starts at 80,136 px as reported. The NCC score is low because a Plasma "Donate to KDE" notification covers the right half and the panel the bottom. [`05`](../verification/phase2/geometry/kwin/05-s2-windowed-screen.png) shows the Wayland game's content (red marker top left) at 40,116 px = 2 × 20,58, under KWin's title bar. [`01`](../verification/phase2/geometry/kwin/01-s1-windowed-screen.png), [`04`](../verification/phase2/geometry/kwin/04-s1-x11-fullscreen-screen.png), [`06`](../verification/phase2/geometry/kwin/06-s2-fullscreen-screen.png) as the table says.
- Not shown: frames from a real KWin capture (the portal path; its geometry is what this chain returns). The fullscreen marker's "outside" probe falls off-screen and means nothing.
- Load in the guest: 2.35 at the start, 2.24 at the end.

### Not run: nested COSMIC with two outputs

Nested cosmic-comp makes one output, whatever is asked. Its x11 backend needs DRI3, which Xvfb lacks, so it falls back to winit, which opens one window ([`compositor-backend.log`](../verification/phase2/geometry/cosmic-two-outputs/compositor-backend.log)); the x11 backend itself adds one window at init ([`cosmic-comp-outputs-in-source.txt`](../verification/phase2/geometry/cosmic-two-outputs/cosmic-comp-outputs-in-source.txt)). The session lists one `wl_output` ([`wl-output-count.txt`](../verification/phase2/geometry/cosmic-two-outputs/wl-output-count.txt), [`globals.json`](../verification/phase2/geometry/cosmic-two-outputs/globals.json), [`cosmic-randr.txt`](../verification/phase2/geometry/cosmic-two-outputs/cosmic-randr.txt)). Not a pass. Covered only by `cosmic::tests::a_window_across_two_outputs_is_on_the_one_holding_most_of_it` and by sway's two-output phases above.

## Portal picks on KWin (2026-12-03, `lane/kde-box`)

A window picked in the ScreenCast portal's dialog was never measured: the portal names no window, and the pipeline then assumed 0,0. Now the portal asks for a *picked* window (`WindowQuery::picked`). The query carries KWin's node name `kwin-screencast-<desktop file>` as the app id hint, plus the frame's size. KWin's provider answers only when exactly one window's frame or client size × its scale fits. Its content is the frame geometry (title bar included), as KWin's window capture shows it. A window not placed within 2 s gets `GameUnplaced`: nothing is drawn over the screen. The report and the live KDE VM runs (windowed, maximized, fullscreen, two same-size windows): [`kde-box.md`](kde-box.md).

## Not shown live

- **Scale 2.0 from buffer pixels on sway and COSMIC.** sway's toplevel capture delivers logical-size frames even for a HiDPI client (scale 1.0 is right there); the nested COSMIC has one output at scale 1. On KWin the chain was given 2× frames and answered right, but not through a live capture.
- **COSMIC with two outputs** (above).
- **Phase 9** of the first sway run didn't reach desktop size: foot ended at 876×523 after leaving fullscreen. It counts only as another windowed sample.

## Follow-up: no busy loops (2026-12-02)

The verifier found a latent spin in `resolver.rs`: the thread watched the provider's event descriptors in every state, but only a query reads them, and nothing is queried after `pause()` or `reset(None)`. COSMIC's socket is readable after a change to any window, so `poll` returned at once forever. Fixed:

- The thread watches provider descriptors only while it can query (a query and a frame size).
- An event's query that leaves them readable mutes them until the next cadence query.
- `pause()` wakes the thread so it goes idle at once.
- Idle, it wakes once a second.

Test: `geometry::resolver::tests::a_readable_provider_socket_never_makes_the_thread_spin`. A provider whose socket stays readable must cost at most 5 loop passes in 300 ms while capturing, paused and with no query. With the old watching restored it fails: 15 passes and 15 queries while capturing, 182,050 paused, 186,860 with no query ([`spin-before-fix.txt`](../verification/phase2/geometry/spin-before-fix.txt)).

XWayland now reads the root window's size at each query instead of once at connect. The fallback conversion (no same-named RandR monitor) would otherwise go stale after a hotplug. This change has no test: it needs an X server whose screen is resized.
