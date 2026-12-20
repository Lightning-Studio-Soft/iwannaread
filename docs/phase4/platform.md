# macOS platform pieces: capture, hotkeys, menu-bar item, read on press

Phase 4 gives macOS what Linux and Windows have below the overlay: window and display capture, global shortcuts, the
tray (a menu-bar item) and read on press. The overlay itself (the AppKit backend of the surface API) and the app's
wiring are separate work; "What `crates/app` must call" lists what the app needs.

**Status: works on a Mac (Apple silicon, macOS 26.6, one 2x display).** The native unit tests pass and the desktop run
passes 28 of 28 checks: window and display capture, the shortcuts, the menu-bar item, read on press. "What the runs
found" has the surprises, "Not checked" what is left. The app itself has not run on macOS.

## What was built

### Capture (`crates/capture/src/macos/`)

`default_backend()` on macOS is `SckCapture` (id `screencapturekit`), ScreenCaptureKit through the objc2 bindings
(`objc2-screen-capture-kit` and friends, Zlib OR Apache-2.0 OR MIT, allowed by deny.toml).

- **Targets.** `CaptureTarget::Window { handle }` with `cg:<window number>` (or a bare number) from
  `list_windows_macos()`: `SCContentFilter(desktopIndependentWindow:)`, content of that window only, whatever covers
  it. `CaptureTarget::Output { name }` with a display id in decimal (`displays()`), empty or `main` for the main
  display: `SCContentFilter(display:excludingApplications:exceptingWindows:)` excluding iwannaread's own app.
- **Pixels.** BGRA, `scalesToFit` off, the size set from the window's points times its display's backing scale
  (`maths::pixel_size`), so a frame is real pixels (1280x800 for a 640x400-point window at 2x). sRGB colour space, no
  cursor, no window shadow. A size change calls `updateConfiguration` rather than restarting the stream.
- **What a window frame holds.** The whole window, title bar included: macOS has no public way to find another
  app's content rectangle without Accessibility, and asking for Accessibility to trim a title bar is a bad trade.
  `Frame::geometry.content` is the window rectangle, so boxes map right; OCR sees the title too. Games that run
  borderless or full screen have no title bar.
- **Geometry.** Quartz global coordinates are points with the origin at the top left of the main display, which is
  iwannaread's global logical space as it is, and a display's scale is its mode's pixel width over its bounds' width
  (`maths::scale_of`). The window is looked up every 50 ms (`CGWindowListCopyWindowInfo`, microseconds) while frames
  are awaited; a move, resize, display change, minimise or restore yields an idle frame with the new geometry
  (`None` while minimised or off screen, as on Windows). The display is the one holding most of the window
  (`maths::display_for`). Display frames carry the display's logical rectangle, provider `output`.
- **Damage** is exact, by comparing each frame with the last (`windows_maths::changed_rect`, shared with Windows);
  ScreenCaptureKit's own idle frames (status other than complete) are not handed on.
- **Clock.** `clock::monotonic_now` on macOS is `CLOCK_UPTIME_RAW` (`mach_absolute_time` in nanoseconds), the host
  clock ScreenCaptureKit stamps frames with, so a frame's time is its presentation time. The bus clock
  (`iwr_bus::clock`) now uses the same clock on macOS. A stamp before the capture started or after the frame arrived
  is replaced by the arrival time (`maths::frame_time`).
- **The overlay.** A window capture shows only the game's window, so nothing over it. A display capture leaves this
  process out explicitly, because `sharingType = .none` is not a promise: ScreenCaptureKit is reported to record such windows anyway
  since macOS 15 (research_notes, "Real time screen translator design", screen_capture.md). On macOS 26.6 a display
  capture from another process did leave one out (`02-display-panel-sharing-none.png`). The filter excludes
  this app when ScreenCaptureKit lists it in `SCShareableContent.applications`: its later windows too, with no gap,
  and `excludes_overlays()` is true. Otherwise the filter excludes each of the app's windows
  (`SCContentFilter(display:excludingWindows:)`) as a best effort only: a window of ours the filter misses rebuilds it
  (`updateContentFilter`, at most once every 3 s, `maths::RebuildLimiter`, so a window ScreenCaptureKit never lists
  can't make every frame a rebuild) and drops the frames presented before the new filter (`sck.rs`
  `keep_own_windows_out`). The window list is read when a frame is taken, not when it was drawn, so a short-lived
  window of ours (the menu-bar menu, a tooltip, Settings closing) can still be in a frame. On this path
  `excludes_overlays()` is false and a warning is logged once when the capture starts, so the pipeline's own guard
  against reading the overlay takes over.
- **No permission.** Without Screen Recording, `start` fails with `CaptureError::NotAllowed(NO_PERMISSION)` (a new
  variant whose text is the sentence; Linux and Windows still use `PermissionDenied`), so the pipeline's error shows
  `iwr_capture::NO_PERMISSION` ("iwannaread may not record the screen: allow it in System Settings, Privacy &
  Security, Screen Recording, then start iwannaread again"). The user-declined status (-3801) is logged with it. `screen_recording_allowed()` checks without asking;
  `request_screen_recording()` shows macOS's prompt once.
- **Geometry provider.** `detect_provider()` on macOS returns `QuartzWindowProvider` (id `quartz`): a window by
  handle, or by title, owner or pid, with its display.
- **Pick by click.** `crates/pipeline/src/capture.rs` `window_at` uses `window_at_macos`: the frontmost pickable
  window under the point (layer 0, another process, on screen, visible, at least 32 points).

### Hotkeys (`crates/bus/src/machotkey.rs`)

`default_provider()` and `detect_provider()` return `MacHotkeys` (id `carbon-hotkey`) on macOS, with the CLI verbs as
the fallback when it cannot start.

- **Carbon `RegisterEventHotKey`**, the API macOS's own apps use for global shortcuts: it needs no permission (no
  Accessibility, no Input Monitoring) and sees only the registered combinations, never other keys. Registered with
  `kEventHotKeyExclusive`, so a combination another app holds comes back `eventHotKeyExistsErr`.
- Calls run on the main thread (through the main dispatch queue), which must run an `NSApplication` or Carbon event
  loop; with no loop answering within 5 s, `register` returns `HotkeyError::Unavailable`.
- **Key mapping** (`Trigger::to_macos`): Super is Command, Alt is Option; letters, digits, F1 to F20, arrows, Home,
  End, Page Up and Down, Insert (Help), Delete, Return, Tab, Space, Escape and Backspace map to ANSI virtual key
  codes. F21 to F24 have no Mac key and are refused.
- **`unavailable()`** gives a sentence per key that cannot be bound: taken by another program, kept by macOS, one of
  macOS's own shortcuts (read from `CopySymbolicHotKeys`, such as Command-Space), which names System Settings,
  Keyboard, Keyboard Shortcuts, or refused for another reason. A refused key never unbinds the others.
- **Option alone depends on the version.** macOS 15 answers `eventInternalErr` (-9868) for a combination whose only
  modifiers are Option or Option-Shift, on purpose, to keep key loggers from seeing typed characters (an Apple
  engineer on the Apple Developer Forums, thread 763878, "Using RegisterEventHotkey with option and shift modifiers
  doesn't working anymore"). macOS 26.6 binds them, with a function key or a letter, and the function keys fired. Where
  it is refused, that key gets the sentence "was refused by macOS: some versions refuse Option and Option-Shift alone;
  add Control or Command".
- **Default shortcuts on macOS** (`iwr_store::settings::DEFAULT_HOTKEYS_MACOS`): Control-Shift with the same letters
  (A, H, R, S, P) instead of Option-Shift, since macOS 15 refuses Option-Shift and Control-Option is VoiceOver's
  modifier. All five register on macOS 26.6.
- **Hold keys.** `hold-peek` sends `hold-peek:released` from the key-up event. Auto-repeat is ignored while a key is
  down.

### Menu-bar item (`crates/bus/src/tray/macos.rs`)

The same API as Linux and Windows (`TrayIcon::spawn`, `set_paused`, `pause_handle`, `TrayAction`): an `NSStatusItem`
with the 36-pixel iwannaread icon at 18 points (greyed while paused) and the tooltip "iwannaread: Translating" or
"Paused". A left click is `Activate`; a right click or Control-click opens the menu: Arrange, Settings, Pause (a
check mark while paused), a separator, Quit. Everything runs on the main thread; dropping the `TrayIcon` removes the
item.

### Read on press (`crates/bus/src/macpress.rs`)

`press::watch` with a ScreenCaptureKit window handle starts `MacPressWatch` (id `quartz-event-tap`): a **listen-only
Quartz event tap** at the annotated session tap, on a thread of its own with a `CFRunLoop`.

- **Why this way.** A listen-only tap gets a copy of each event after it is routed; it can't delay or change the
  game's input. It is also the least a Mac asks for: clicks need no permission, and keys need **Input Monitoring**,
  the narrowest grant that lets an app see another app's keys. An `NSEvent` global monitor would need
  Accessibility, which also lets an app control the computer.
- **What counts.** Return, keypad Enter or Space sent to the game's process (the annotated tap names the target
  process), auto-repeat dropped; a left click whose window, under click-through overlays, is the game's window.
  Every other key is dropped on its key code and never logged (`macpress::advance`, tested).
- **Without Input Monitoring** the watcher still starts and reads on clicks. `PressWatch::note()` (a new default
  method, `None` elsewhere) returns `macpress::NO_INPUT_MONITORING`: "Enter isn't watched: allow iwannaread in System
  Settings, Privacy & Security, Input Monitoring. Clicks in the game still read, and the read-now shortcut reads at
  any time." The watcher never asks by itself: `request_input_monitoring()` shows macOS's prompt, for the moment the
  user turns read on press on.
- When macOS disables the tap (a slow callback), it is switched on again at once.

## What `crates/app` must call

All of it is the code the app has for Linux and Windows, with the `cfg` widened to macOS:

1. **The main thread must run AppKit's loop** (`NSApplication`), which the AppKit surface backend does. Hotkeys and
   the menu-bar item dispatch onto it and time out (5 s for hotkeys, 10 s for the tray) if nothing runs it.
   `TrayIcon::spawn` and `MacHotkeys::new` may be called from any thread.
2. **Tray:** `TrayIcon::spawn(TrayOptions::default(), |action| ...)`, `pause_handle()`, the `TrayAction` mapping as on
   the other systems. `iwr_bus::tray` is compiled on macOS now.
3. **Hotkeys:** `detect_provider(&PortalOptions::new(APP_ID))` returns the Carbon provider. After `register`, show
   `provider.unavailable()`'s sentences and offer `iwannaread ctl <verb>` for those ids, as on Windows.
4. **Capture permission:** before the first capture, `iwr_capture::screen_recording_allowed()`; if false, show
   `iwr_capture::NO_PERMISSION` with a button that calls `request_screen_recording()`. `start`'s
   `CaptureError::NotAllowed` carries the same sentence as its text. macOS 26 also asks once more before the first capture.
5. **Read on press:** `press::session_allows()` is `Ok` on macOS. When the user turns read on press on, call
   `iwr_bus::macpress::request_input_monitoring()` once, start `press::watch("screencapturekit", handle, sink)`, and
   show `watch.note()` under the switch when it is `Some`.

## Tests

| What | Where | Result |
|---|---|---|
| Capture maths: scales, display choice, pixel sizes, window and display geometry, handles, `CMTime`, frame times, frame interval, which windows are pickable, when a window counts as closed, the filter rebuild limiter | `cargo test -p iwr-capture --lib -- macos_maths` on Linux | 12 passed |
| Key mapping to Carbon modifiers and key codes; registration outcomes (taken, kept by macOS, a macOS shortcut, Option and Option-Shift refused but not Shift alone, any other refusal leaving the other keys bound) with a fake registrar; press filtering (keys, auto-repeat, other apps, clicks through an overlay); handles; the menu | `cargo test -p iwr-bus --lib` on Linux | 60 passed |
| The macOS code compiles and passes clippy | `cargo clippy -p iwr-capture -p iwr-bus --lib --target aarch64-apple-darwin -- -D warnings`, `cargo clippy -p iwr-bus --all-targets --target aarch64-apple-darwin -- -D warnings`, `cargo clippy -p iwr-capture-probe --target aarch64-apple-darwin -- -D warnings` | clean |
| The macOS defaults are the Linux ones with Control-Shift for Option-Shift | `cargo test -p iwr-store --lib settings` on Linux | passed |
| Linux and Windows unchanged | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test -p iwr-capture -p iwr-bus -p iwr-pipeline -p iwr-store`, `.#windows` `cargo check --workspace --all-targets --target x86_64-pc-windows-gnu`, `cargo deny check`, `scripts/notices.sh --check`, `scripts/packaging/flatpak-sources-check.sh` (after regenerating `cargo-sources.json`: six new objc2 crates, nothing else changed) | all pass |
| Native unit tests on the Mac | `scripts/mac/sync.sh test -p iwr-capture -p iwr-bus -p iwr-pipeline -p iwr-store -p iwr-capture-probe` | 331 passed, 0 failed, 8 ignored (`mac-tests.txt`) |
| Capture, shortcuts, menu-bar item and presses on the Mac's desktop | `scripts/mac/sync.sh run build -p iwr-capture-probe -p iwr-bus --bins --examples`, then `tools/capture-probe/mac/run.sh <out-dir>` | 28 of 28, twice in a row (`results.jsonl` is the second) |
| Without Screen Recording | `iwr-capture-probe output` as a fresh app bundle with no grants, started with `open` | `screen_recording` false, and the error is `NO_PERMISSION` word for word (`no-permission.jsonl`) |

## What the runs found

Evidence is in [`docs/verification/phase4/platform/`](../verification/phase4/platform/). `desktop.sh` runs inside the
S6 runner app; every click is guarded by the window under it and every key by the frontmost app.

| Claim | Evidence |
|---|---|
| A window capture is the window in real pixels, title bar included, nothing over it (the panel is missing): 1280x864 for 640x432 points, fill 40,120,200 to within 1 | `01-window-capture.png`, `window.jsonl` |
| The geometry follows a move and a resize, is `None` while minimised and returns on restore; the app quitting ends the capture | `window.jsonl` against `game-script.jsonl` |
| With its app still running, a window closed and released ends the capture; one ordered out, or closed but kept by its app, is away (`None`) and comes back | `window-close.jsonl`, `window-order-out.jsonl`, `window-close-kept.jsonl` against `game-*.jsonl` |
| A display capture leaves out the process that takes it (`excludes_overlays` true): another process sees all of the test game's window and its shared panel, the game's own capture neither | `shares` in `display.jsonl` and `self-capture.jsonl` |
| Another process's panel is in a display capture when shared, and was left out with `sharingType = .none` | `03-display-panel-shared.png`, `02-display-panel-sharing-none.png`, `display.jsonl` |
| Five starts and stops in one process, of a display and of a window, each give a frame | `restart.jsonl` |
| Each of five shortcuts fires once while its key is held with auto-repeat, `hold-peek` reports its release, a second provider is told the key is held, the five defaults bind | `platform.jsonl` |
| The menu-bar item shows, its menu opens with Pause ticked, the click and each menu item give their action (posted the way AppKit sends them, not clicked) | `04-menu-bar-item.png`, `05-menu.png`, `platform.jsonl` |
| Return, keypad Enter, Space and a click in the game count, through the click-through panel too; auto-repeat, the letter A, and input in another window don't | `platform.jsonl`, `inject.jsonl` |

- **Bug fixed: minimising the game ended the capture** ("the window closed"). `CGWindowListCopyWindowInfo` with
  `optionIncludingWindow` gives an empty list for a minimised window on macOS 26.6. `cg::window` now looks in the list of
  all windows before it calls a window closed (`maths::window_state`).
- **A closed window is not always closed.** For a window minimised, ordered out, or closed by an app that keeps it, the
  window lists, `SCShareableContent` and the stream's status say the same (`window-states.txt`), so all three read as
  away and the capture waits. Only a released window leaves the lists, at its app's next event (`closed-windows.txt`),
  and ends the capture. So after closing a game window whose app keeps it, iwannaread waits for it until the app quits
  or the person picks another window; no public signal we found tells that from a minimised game (the window bounds
  were not compared). **What the person reads is wrong in both cases:** after 2 s without a place the pipeline says "Your
  desktop does not say where the game's window is, so translations show in this bar instead of over the game"
  (`crates/pipeline/src/capture.rs` `UNPLACED`), written for compositors that never say. Windows takes the same path for a
  minimised game. Read in the code, not seen in a run; the app work has to say that the window is minimised or closed.
- **A second process of the same program can't start a capture** while a first one that captured a display and stopped
  is still alive: `startCapture` never answers (our 5 s timeout ends it), and later tries in that process start but may
  give no frame. A small Swift program (`second-process.swift`) does the same to its own second process and neither affects the other
  (`second-process.txt`), so this is macOS, it goes by program, and other apps' captures don't block ours. iwannaread
  captures from one process; two copies running at once would meet it. Seen once (that run's log is not committed), with three captures of one program
  running: macOS stopped one stream (-3821) as another process ended its own.
- **Function keys need the `fn` flag when injected**, as a keyboard sets it: the run posts Control-Shift-F13 with it and
  without it, and only the first fires (`inject.jsonl`, `platform.jsonl`).
- **An injected key's modifiers stay set in the shared event state**, from a private event source too, until a later
  event clears them (`event-flags.txt`): an early run left `fn` set. The injector now ends every key with a
  flags-cleared event and fails if a modifier is left; the run checks again at its end (`flags.jsonl`).
- **Option-Shift-F14 and F15 are macOS shortcuts**, so they come back with that sentence (`system_shortcuts` in
  `platform.jsonl`).
- macOS draws its "being shared" badge over the window's title-bar buttons while a window is captured, also in the frames.

## Not checked

- Read on press without Input Monitoring: the runner app had it, so neither the clicks-only mode nor its note was seen.
- Real mouse clicks on the menu-bar item, and the item on a crowded menu bar.
- macOS before 26.6, Intel Macs, more than one display, a 1x display, moving a window between displays, full-screen
  games and other Spaces (an off-screen window there now reads as away, not closed).
- The per-window exclusion fallback: ScreenCaptureKit listed the probe, so it was not needed. Whether it lists
  iwannaread itself, and how the 5 s main-thread timeout behaves, need the real app.
- The Control-Shift defaults take Control-Shift-A, H and P (and the other two) from text fields in other apps while
  iwannaread runs: Cocoa binds Control-Shift-A to select to the start of the line, and similar; the user can rebind
  them in Settings.
