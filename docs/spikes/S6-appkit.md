# Spike S6, AppKit half: a throwaway AppKit overlay against the draft surface API

Date: 2026-10-09. Phase 1, item "S6 · Surface API checkpoint" in [`ROADMAP.md`](../../ROADMAP.md). The Win32 half is separate.

**Question.** Can a borderless, non-activating `NSPanel` give the draft surface API's overlay semantics on macOS, as defined in [`docs/surface-api.md`](../surface-api.md)? Those semantics are: above full-screen apps, click-through, never focused, and an input region (the grip in Reading mode, everything in Arrange). Where AppKit differs, how should the API change?

**Status: yes, with a proxy window for the grip** (attended runs on 2026-10-09, [results](#results-the-attended-runs-attended3-and-attended4)). All 41 checks pass in `attended4`:
- the panel stays above a window and above a full-screen app;
- Reading is click-through, and keys reach the app;
- the overlay never becomes key, its app never becomes active, and the app keeps its key window, in Reading, in Arrange and over full screen;
- Arrange takes clicks without taking focus, and the drag moves the panel;
- `sharingType = .none` keeps it out of `screencapture`;
- text is sharp at 2x.

`occlusionState` updates a moment after the window appears. In `attended3` the visibility check read it straight after the show and failed (40/41); `attended4` refreshes the state until it turns visible, which took 79 ms, and passes.

For the input region, a separate small proxy panel over the grip met every case. Toggling `ignoresMouseEvents` loses clicks made as the pointer arrives, and `hitTest:` or transparent pixels never pass clicks to other apps.

Getting there took four runs: the first was blocked by macOS 26's screen-capture consent prompt, the second by the Dock's click-through full-screen window, and the third read `occlusionState` too early ([what the runs found](#what-the-attended-runs-found-about-testing)).

Machine: MacBook, Apple silicon, 24 GB, macOS 26.6 (25G72). One display: built-in 2880×1864 panel, 1710×1107 points at backing scale 2, with a notch. No external display was attached.

## What was built (`spikes/appkit-overlay/`)

| Part | Language | What it does |
|---|---|---|
| `src/mac.rs` → `s6-overlay` | Rust, objc2 0.6 / objc2-app-kit 0.3 | The overlay surface. One borderless `NSPanel` (`.nonactivatingPanel`) covering the chosen `NSScreen.frame`: level 1000 (`NSScreenSaverWindowLevel`), collection behaviour `canJoinAllSpaces \| canJoinAllApplications \| fullScreenAuxiliary \| stationary \| ignoresCycle`, transparent, no shadow, accessory activation policy, `orderFrontRegardless`. A subclass returns `canBecomeKeyWindow = false` (`true` only for keyboard on-demand) and `canBecomeMainWindow = false`. It draws a 58% black backplate with Latin and Japanese text and a grip pill, either with `drawRect:` or into a `CAMetalLayer` (the layer wgpu uses). Modes, input regions and strategies change at run time through a control file. Every mouse-down the window server routes to it is logged, whether or not a view takes it |
| `harness/Runner.swift` → `IWR S6 Runner.app` | Swift | The only binary that needs privacy grants. It posts guarded `CGEvent` clicks, drags and keys, takes `screencapture` shots, reads pixels, asks `NSWorkspace` for the frontmost app and `NSWindow.windowNumber(at:)` for hit-testing, and lists our windows from `CGWindowList` (never anyone else's names) |
| `harness/Target.swift` → `IWR S6 Target.app` | Swift | The "game": a normal activating app with a flat-colour window, which logs every click, key, activation, key-window change and full-screen transition |
| `scripts/run.sh` | bash | The scenario; see [the checks](#the-checks-the-attended-run-makes) |
| `scripts/build.sh`, `mac.sh`, `collect.sh` | bash | Build on the Mac, start runs through LaunchServices, copy the evidence back and make the zoom and overview images |

**Why Rust for the overlay and Swift for the harness.**
- The AppKit backend will live in the Rust iced_layershell fork. So the prototype shows the exact objc2 code it needs: `define_class!` subclasses of `NSPanel` and `NSView` overriding `canBecomeKeyWindow`, `sendEvent:`, `hitTest:`, `isFlipped` and `acceptsFirstMouse:`; `NSTimer`/`NSEvent` monitor blocks; and the `CAMetalLayer` setup. All of it compiled after two small fixes, and both content kinds start (the Metal overlay reported `content: Metal` in the dry run). Whether the Metal content actually renders is shown only by the attended run's screenshot.
- The harness is not product code. Single-file Swift needs no crates and builds with `swiftc`, which already exists on the Mac. It is also the simplest way to make a small app bundle that owns its privacy grants.

**Input-region strategies.** AppKit has no input-region API: a window either takes the mouse or ignores it as a whole (`ignoresMouseEvents`). The prototype implements five ways to emulate `InputRegion::Rects`, all switchable live:

| Strategy | How |
|---|---|
| `toggle-poll` | Flip `ignoresMouseEvents` from an 8 ms timer that polls `NSEvent.mouseLocation` |
| `toggle-monitor` | Flip it from a global mouse-moved monitor (pointer outside) plus a tracking area (pointer inside); no timer |
| `hittest` | Keep the window hit-testable and return nil from `hitTest:` outside the rects |
| `alpha` | Keep it hit-testable and rely on the window server skipping fully transparent pixels |
| `proxy` | Keep the full-screen window click-through, and put a second, small non-activating panel over the rects (fill alpha 0, and 0.01) |

## Results: the attended runs (`attended3` and `attended4`)

Both ran on 2026-10-09, unlocked, with both grants, through LaunchServices, 64 s each: [`attended3`](../verification/phase1/s6-appkit/attended3/) ([overview](../verification/phase1/s6-appkit/attended3/s6-appkit-overview.png)) and [`attended4`](../verification/phase1/s6-appkit/attended4/) ([overview](../verification/phase1/s6-appkit/attended4/s6-appkit-overview.png)). Every click went through the guard, and none was refused. The two agree on everything below; `attended4` differs only in the visibility check, which waits for `occlusionState`. The tables give `attended3`'s numbers; `attended4`'s strategy matrix and race counts are the same.

| Check (from `s6-appkit-results.jsonl`) | Result |
|---|---|
| Level 1000 in AppKit and the window server; collection behaviour; borderless non-activating style; `hidesOnDeactivate` off; covers the whole screen; backing scale 2 | pass |
| Overlay can't become key or main; its app never active; the test app stays frontmost and keeps its key window after the overlay appears | pass |
| Reading: the backplate is drawn and the app shows beside it (pixel probes); clicks on the panel and beside it reach the app; keys reach the app and the overlay gets none | pass |
| Arrange: takes mouse events; clicks on the panel and outside go to the overlay; focus, key window and keys unchanged; a +150/−60 pt drag moves the panel and the app sees nothing | pass |
| Full screen: the app is frontmost in its own Space; the overlay is on that Space, its backplate drawn, the app visible through it; a Reading click reaches the app; an Arrange click goes to the overlay; focus unchanged | pass |
| Metal content (a `CAMetalLayer` cleared to alpha 0, like wgpu): backplate drawn, app visible, a Reading click reaches the app | pass |
| `overlay_visible_on_active_space`: on the active Space, `isVisible`, and `occlusionState` contains `.visible` | **pass in `attended4`**. In `attended3` it failed: the state was read straight after the show, before `occlusionState` had updated. Refreshing it showed `.visible` 79 ms later. Over full screen, read later in the run, it was `.visible` in both runs. The control panels show it unset only because their state was written once, at startup, and never refreshed |

**Input-region strategies** (25 guarded clicks: the grip, the panel's text, and outside the panel, with the region set to the grip):

| Strategy | Cases met | What happens |
|---|---|---|
| `proxy`: a second small non-activating panel over the grip (alpha 0, and 0.01) | **3/3 and 2/2** | The big window never takes the mouse, so nothing toggles and nothing races. The proxy panel is never key |
| `toggle-monitor`: flip `ignoresMouseEvents` from a global mouse-moved monitor | 3/3 | But it races (below) |
| `toggle-poll`: flip it from an 8 ms timer | 3/3 (3/3 with Metal) | But it races (below) |
| `hittest`: return nil from `hitTest:` outside the grip | 1/3 | Clicks on the panel's text and outside are swallowed: they never reach the app below |
| `alpha`: rely on transparent pixels | 1/3 (1/3 with Metal) | Same: the window server does not pass clicks through transparent pixels, not even a `CAMetalLayer`'s alpha-0 pixels |

**Races** (move onto or off the grip, click after 0, 10 or 40 ms, 3 trials each way):

| Strategy | 0 ms | 10 ms | 40 ms | Toggle latency |
|---|---|---|---|---|
| `toggle-monitor` | 0/3 in, 0/3 out | 3/3, 3/3 | 3/3, 3/3 | 1.0–1.4 ms |
| `toggle-poll` | 0/3, 0/3 | 2/3, 1/3 | 3/3, 3/3 | 3.1–6.0 ms |

A click that arrives with the pointer goes to the wrong window under either toggle. The proxy has no toggle to lose. Both toggles cost almost nothing when idle (0.01 s of CPU in 2 s).

**Other measurements:**
- **Capture exclusion:** with `sharingType = .none`, the overlay is absent from `screencapture` (the panel's pixel equals the baseline), on macOS 26.6.
- **Keyboard on demand** (`canBecomeKey = true` on a non-activating panel): clicking the panel makes it key and it takes the typed key (overlay 1, app 0). The test app stays frontmost, but the overlay's app reports active. Keys go to the panel until another window is clicked, so a settings sheet can work this way, but not the translation overlay.
- **Full-screen controls:** a level-1000 panel *created while* a full-screen Space is active shows there with any collection behaviour, even none, with an accessory or a regular activation policy. Whether the flags are needed for an overlay that exists *before* the app goes full screen was not tested separately; the main overlay, with all the flags, appeared over full screen.
- **Launch through LaunchServices** (`open`, as a user would): the frontmost app does not change, and the overlay's app is not active.

## What the attended runs found about testing

- **macOS 26 asks again before an app captures the screen without the picker.** Even with Screen Recording on, the first `screencapture` from the runner raised a prompt: "IWR S6 Runner is requesting to bypass the system private window picker and directly access your screen and audio", with Allow and Open System Settings ([`attended1`](../verification/phase1/s6-appkit/attended1/s6-appkit-01-reading-over-window.png)). It showed a full-screen shield at the Dock level until it went away, and the click guard refused nearly every click under it. Product capture (Phase 4) should use ScreenCaptureKit's content picker or plan for this re-consent.
- **The Dock keeps a full-screen, click-through window at the Dock level (layer 20).** The window server routes clicks through it (`windowNumberAtPoint` returns the app below), but `CGWindowList` puts it above every normal window. A click guard built on the window list therefore refused every click in [`attended2`](../verification/phase1/s6-appkit/attended2/). `run.sh` now skips the Dock's pid; the test clicks are far from the Dock bar.
- **Rebuilding the runner loses its grants**, so harness fixes go into `run.sh`, which the runner only executes.
- **The overlay writes `state.json` only after a command or a click**, so a check that reads it right after the show sees values from before macOS updated them. `attended3`'s visibility check failed that way; `attended4` re-sends the current mode until `occlusionState` is `.visible`.
- **Window captures can show the desktop.** The capture rectangle is the test window's frame, so a few pixels behind its rounded corners (and in `attended1`, a 22 px strip beside the window, which held another app's text) were someone else's content. `collect.sh` now greys out everything outside the window (found by the test app's own blue) before anything is committed, and drops a capture it cannot mask. The full-screen captures show only the test app and the recording indicator.
- A refused race click left `toggle_latency_ms` empty, which made the results file invalid JSON and the summary empty in `attended1`. Fixed.

## The locked dry run (before the attended run)

Two runs of the overlay on the locked Mac ([evidence](../verification/phase1/s6-appkit/locked-dry-run/)).
- A dry run of the whole scenario (`DRY=1`, no clicks, keys or screenshots), started through LaunchServices exactly like the real run.
- A two-second run that records `NSPanel`'s defaults before the overlay overrides them.

The checks below read the overlay's own state (`state.json`) and the window server's list (`CGWindowList`).

| Check | Result | Evidence |
|---|---|---|
| Level 1000 in AppKit, and layer 1000 in the window server | pass | `s6-appkit-state-01-reading.json`, `s6-appkit-windows-01-reading.json` |
| Collection behaviour `0x40151` (all spaces, all apps, full-screen auxiliary, stationary, ignores cycle) | pass | `s6-appkit-state-01-reading.json` |
| Style mask 128: borderless and non-activating | pass | same |
| `canBecomeKey`, `canBecomeMain` and `isKey` all false; the overlay's app never active after `orderFrontRegardless` | pass | same |
| `ignoresMouseEvents` true in Reading (empty region), false in Arrange (full) | pass | `s6-appkit-results.jsonl` |
| Each strategy sets the window up as designed: toggles ignore while the pointer is off the grip; hittest and alpha take the mouse; the proxy window takes the mouse, is visible and is not key | pass | `strategy_state` records in `s6-appkit-results.jsonl` |
| The test app kept its key window when the overlay appeared and in Arrange (no `window_resign_key`, no `app_inactive`) | pass | `s6-appkit-target.jsonl` |
| Backing scale 2 for the window and the screen; the window covers the whole screen, `[0,0,1710,1107]` | pass | `s6-appkit-state-01-reading.json`, `s6-appkit-screens.json` |
| Frontmost app is the test app; overlay visible on the active Space; full screen entered | **not testable while locked**: the frontmost app is `loginwindow`, the overlay is occluded by the lock screen, and the test app cannot enter full screen. These are the 7 failures in `s6-appkit-summary.json` | `s6-appkit-run.log` |

`s6-appkit-env.txt` was collected before `run.sh` stopped recording the host name; the host name was removed from that one file by hand.

## Findings from the locked run and measurements

1. **macOS has no fractional scale; it renders at 2x and downsamples.** The panel is 2880×1864 physical pixels. AppKit reports 1710×1107 points at `backingScaleFactor` 2, so apps render 3420×2214 and the window server scales that down by 0.84 ("More Space"). The backend should report the integer backing scale and render at points × 2. It must not try to match physical pixels: unlike `wp_fractional_scale_v1` on Wayland, there is nothing finer to match. A crisp-text check therefore has to read the 2x backing store, which is what `screencapture` saves ([`s6-appkit-displays.txt`](../verification/phase1/s6-appkit/locked-dry-run/s6-appkit-displays.txt), [`s6-appkit-screens.json`](../verification/phase1/s6-appkit/locked-dry-run/s6-appkit-screens.json)).
2. **The work area and the notch are separate facts.**
   - `NSScreen.frame` is the whole screen. The overlay covers it, including the menu bar and the notch, and stays click-through there.
   - `visibleFrame` = `[0,34,1710,983]` excludes the 34 pt menu bar and the 90 pt Dock.
   - `safeAreaInsets.top` = 33 pt is the notch.
   - The panel must be placed inside the safe area, and usually inside the work area too. The draft `Output` has only `rect`.
3. **AppKit's global coordinates are y-up from the primary screen's bottom-left.** Quartz events, `CGWindowList` and `screencapture -R` are y-down. The prototype keeps everything in global top-left points (the surface API's convention) and flips only window frames and `NSEvent.mouseLocation`, against the height of `NSScreen.screens[0]`. With a flipped content view, view-local coordinates are top-left too.
4. **`NSPanel` defaults measured on macOS 26.6** ([`s6-appkit-panel-defaults.jsonl`](../verification/phase1/s6-appkit/locked-dry-run/s6-appkit-panel-defaults.jsonl)):
   - level 0, opaque, with a shadow, taking mouse events, not a floating panel;
   - `hidesOnDeactivate` = **false** for a borderless non-activating panel, despite the common advice that panels hide on deactivation. The backend should still set it explicitly.
5. **Windows can be created from an SSH session, and every property above can be read with no privacy grant.** So Phase 4's L2 tests (level, collection behaviour, `ignoresMouseEvents`, `canBecomeKey`, occlusion) can run headless in CI.
6. **Without Screen Recording, `CGWindowList` hides window names and reports `sharing_state` 0 for every window**, including the overlay, whose `sharingType` is ReadOnly (1). Tests of `exclude_from_capture` must read `NSWindow.sharingType` in the process, or hold the grant.
7. **While the session is locked, the window server reports every window scaled by 0.9 about the screen centre.** The overlay's `CGWindowList` bounds were `[85,55,1540,997]` while its frame was `[0,0,1710,1107]`, and the test window moved the same way. So tests must refuse a locked session, as `run.sh` does, and never assert `CGWindowList` geometry while locked.
8. **Input injection and screenshots need a bundle that LaunchServices started.**
   - TCC charges a process's permissions to its *responsible* process. For anything started over SSH, that is the SSH daemon, which has no grants (`post_event: false`, `screen_capture: false`).
   - Started with `open`, the runner app is its own responsible process (`ppid` 1), and everything it spawns inherits its grants.
   - An ad-hoc-signed bundle is pinned by its code hash. Rebuilding the runner drops its grants, so `build.sh` never rebuilds it unless asked.
   - For Phase 4: development and test builds need a stable signing identity, and hosted CI runners (which cannot grant Accessibility) can run only the property tests.

## The checks the attended run makes

`scripts/run.sh` makes 41 pass/fail checks (6 of them pixel probes against a baseline screenshot), 25 strategy-matrix clicks, 36 race trials and about 20 other measurements. Every click is guarded: the runner refuses it unless the topmost window under the point, ignoring the overlay, belongs to the test app. A refusal is recorded as a failure.

| Section | What it shows |
|---|---|
| B Reading (empty region) | Click-through on the panel and beside it; keys reach the app; the overlay gets none; the frontmost app is unchanged after the overlay appears; the backplate is drawn and the app shows through (pixel probes against a baseline) |
| C Reading with the grip region | Each of the five strategies: clicks on the grip, on the panel text and outside, and who received them. Then the races: move onto or off the grip and click after 0, 10 or 40 ms, 3 trials each way, with toggle latency from the logs. Then 2 s of idle CPU for each toggle strategy. `windowNumberAtPoint` is recorded next to every click, to see whether the window server's own hit-test can replace input injection in CI |
| D Arrange (full region) | Clicks on the panel and outside both go to the overlay; the app stays frontmost and keeps its key window; keys still reach the app; a drag of +150/−60 pt moves the panel and the app sees nothing |
| E Capture exclusion | `sharingType = .none`: is the overlay absent from `screencapture`? |
| F Keyboard on demand | `canBecomeKey = true` on a non-activating panel: does it become key without changing the frontmost app, and where do keys go? |
| G Full screen | The app enters a full-screen Space: is the overlay on it (state and pixels), click-through in Reading, taking the click in Arrange, with focus unchanged? Then six controls: collection behaviours `none`, `canJoinAllSpaces`, `fullScreenAuxiliary`, both, `moveToActiveSpace + fullScreenAuxiliary`, and the full set with a regular (Dock) activation policy |
| H `CAMetalLayer` content | The same Reading checks with Metal content, and the alpha and toggle strategies on it |
| I Launch through LaunchServices | Does starting the overlay app with `open` (as a user would) steal the frontmost app? |

Screenshots: 00 baseline, 01 Reading, 02 Arrange, 03 after the drag, 04 `sharingType = none`, 05/06 Reading/Arrange over full screen, 07 Metal. `collect.sh` adds a ×3 nearest-neighbour zoom of both text lines (08) and a labelled overview.

## How to run it attended (the user's part)

1. **Unlock the Mac** and keep it awake. The run takes about a minute. It opens the test app and the overlay, takes the test app into a full-screen Space and back, injects about 70 clicks, a drag and a few keys into the test app only, and then closes everything and restores the pointer and the frontmost app. **Do not touch the mouse or keyboard while it runs.**
2. **Grant the runner two permissions.** From Linux:
   `ssh user@mac.local 'cd ~/iwannaread-phase0/spikes/appkit-overlay && bash scripts/mac.sh request'`
   Two prompts appear on the Mac:
   - "“IWR S6 Runner” would like to control this computer using accessibility features." Click **Open System Settings**, then in **Privacy & Security → Accessibility** switch **IWR S6 Runner** on (Touch ID or password).
   - "“IWR S6 Runner” would like to record this computer's screen and audio." Click **Open System Settings**, then in **Privacy & Security → Screen & System Audio Recording** switch **IWR S6 Runner** on. If macOS offers **Quit & Reopen**, click **Later**.
   - If no prompt appears, click **+** in each of those two panes and add `~/iwannaread-phase0/spikes/appkit-overlay/build/IWR S6 Runner.app` (press Cmd-Shift-G to type the path).
   - macOS 26 then asks once more, at the first screen capture: "IWR S6 Runner is requesting to bypass the system private window picker…". Click **Allow**. While that prompt is up, its shield blocks every click, so capture once before the real run while you are at the Mac.
3. **Check, run and collect:**
   ```sh
   ssh user@mac.local 'cd ~/iwannaread-phase0/spikes/appkit-overlay && bash scripts/mac.sh preflight'   # post_event and screen_capture: true
   ssh user@mac.local 'cd ~/iwannaread-phase0/spikes/appkit-overlay && bash scripts/mac.sh run attended1'
   nix develop -c spikes/appkit-overlay/scripts/collect.sh attended1
   ```
4. **Afterwards**, remove IWR S6 Runner from both lists (select it, then −), and delete `~/iwannaread-phase0/spikes/appkit-overlay/build` if you like.

## Proposed API changes

These follow from the attended run and the measurements before it.

1. **`Output` describes more than a rectangle.** Add `work_area: Rect` (Wayland: the area left after exclusive zones; AppKit: `visibleFrame`; Win32: the monitor's work area), `safe_area: Rect` (AppKit: `frame` minus `safeAreaInsets`, which excludes the notch; elsewhere the same as `rect`) and `scale: f32`. Panel placement (`subtitle_rect`, `grid_rect`, snapping) should clamp to `safe_area`, and default to `work_area`.
2. **Outputs need a stable id besides a name.** `localizedName` is "Built-in Retina Display", and two identical monitors share a name. Use `Output { id, name }`: the id is the Wayland output name, the RandR output, the Win32 device name, or on AppKit the display UUID (`CGDisplayCreateUUIDFromDisplayID` of `NSScreenNumber`). `OutputSelector::Named` should match the id.
3. **Write the coordinate contract down.** Global logical coordinates are top-left, y-down and in points. On AppKit the backend flips against `NSScreen.screens[0]`, never `NSScreen.main`, which follows the key window and so is meaningless for a surface that is never key. For the same reason, `OutputSelector::Active` cannot mean "the screen with the key window"; make it the output containing the game window (`OutputSelector::Containing(Rect)`), which the app knows from capture geometry.
4. **Keyboard.**
   - `None` is `canBecomeKeyWindow = false`. Confirmed: never key, its app never active, the game keeps its key window in Reading, Arrange and over full screen.
   - `OnDemand` (`canBecomeKey = true` on the non-activating panel) works for a settings sheet: a click makes it key and keys go to it, while the game stays frontmost. It is not for the translation overlay, which must never take keys.
   - `Exclusive` cannot exist without activating the app, so the backend should refuse it (`Err(Unsupported { field })`) rather than degrade silently.
5. **`Layer::Overlay` on AppKit is level 1000 with `canJoinAllSpaces | canJoinAllApplications | fullScreenAuxiliary | stationary | ignoresCycle`.** The overlay created before the app went full screen, with these flags, appeared over the full-screen Space. A panel created *on* a full-screen Space showed with any flags. Keep the full set until a control shows a flag is unnecessary for a pre-existing window.
6. **`InputRegion::Rects` on AppKit is a separate proxy panel per rectangle.** This settles "pointer poll versus a separate small window" in favour of the window, as on Win32:
   - the proxy (a small non-activating panel at alpha 0.01 or 0) met every case and never became key;
   - both `ignoresMouseEvents` toggles sent a click that arrives with the pointer to the wrong window (0/3 at 0 ms);
   - `hitTest:` and transparent pixels, including a `CAMetalLayer`'s, never pass clicks to other apps.

   The proxy follows the panel with a client-side `setFrame`, so drags need no round trip. Report `InputRegionSupport::Exact` for it.
7. **`exclude_from_capture` is `sharingType = .none`, confirmed** for `screencapture` on macOS 26.6 (the overlay was absent and the pixel equalled the baseline). The product's own capture should still exclude the app in its `SCContentFilter`, which the mapping table already says, and report `CaptureExclusion::Excluded`.
8. **`occlusionState` lags.** It turns `.visible` a moment after the window appears (79 ms after the first read in `attended4`), so an L2 test waits for it, or checks pixels, the level and `isVisible`.
9. **Errors can name a missing permission.** Input injection and screen capture need Accessibility and Screen Recording, granted to a bundle that LaunchServices started; capture also raises a separate consent on macOS 26. The backend's error type should be able to say "missing permission: Screen Recording / Accessibility".

## Reproduce

```sh
# Linux: copy the spike to the Mac
cd spikes && tar --exclude=target --exclude=build --exclude=out -czf - appkit-overlay | ssh user@mac.local 'cd ~/iwannaread-phase0/spikes && tar -xzf -'
# Mac: build (keeps an existing runner, so its grants survive), screens, dry run
bash scripts/build.sh
./target/release/s6-overlay list-screens
DRY=1 bash scripts/mac.sh run dry2          # how locked-dry-run was made (it skips the lock check)
# Attended run: see "How to run it attended"; the evidence here is attended3
# Linux: copy a run back
nix develop -c spikes/appkit-overlay/scripts/collect.sh dry2 locked-dry-run
```

## Mac run of 2026-12-05 on phase-2 0fc5fb08 (macOS 26.6, M5, attended)

- **Second prompt.** The first run (`attended5`, not kept) had "IWR S6 Runner is requesting to bypass the system private window picker" on screen in every capture; 38 of 41 checks passed, the three focus checks failed (the prompt held key). After Allow was clicked, `attended6` passed **41 of 41** with no prompt in any capture: [overview](../verification/phase1/s6-appkit/attended6/s6-appkit-overview.png), run data in the same directory.
- **Workspace tests on the Mac** (`IWR_MAC_HOST=… scripts/mac/sync.sh test --workspace`): 733 passed, 0 failed, 11 ignored.
- **Mini games under the S6 panel** (`bash scripts/mac.sh games <name>`, `scripts/games.sh`): `iwr-novel` and `iwr-rhythm` (debug builds, `--autoplay --seed 1 --hold 6000`) with the S6 Reading panel over the lower part of the game window, four captures each every 7 s, in [`games-mac-2026-12-05/`](../verification/phase1/s6-appkit/games-mac-2026-12-05/). Each capture was cropped 12 pt inside the window edge (rounded corners). What they show: novel 01 the chapter card 第一章 / 灯台守の手紙; 02 the first line 夕暮れの港町に、汽笛が長く響いた。 in the dialogue box with the Auto/Skip/Log/Save/Load/Menu labels; 03 the name plate 灯 and 「また猫のせいにする。……」; 04 furigana (つくえ over 机) in 「おじいちゃんの机から…」. Rhythm 01 the song select (3 songs, 3 difficulties, ふつう chosen); 02 the play screen at スコア 0 with the lyric hidden; 03 スコア 9,185, パーフェクト and the lyric 駅のホームで 星を数えた; 04 スコア 23,460, コンボ 15 and the lyric ポケットには 片道切符. In every capture the panel (a placeholder "Translation appears here" text, not iwannaread's own overlay) sits over the dialogue or lyric area and covers part of the game's text. A system notification banner that appeared in the top-right of novel 02 was painted grey (rectangle at the top right) before committing; no other window is in any capture.
- This run does not show translations on the Mac: the spike's panel is static text. The product overlay on macOS is not covered here.
