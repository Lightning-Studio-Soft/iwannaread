# macOS platform pieces: capture, hotkeys, menu-bar item, read on press

Phase 4 gives macOS what Linux and Windows have below the overlay: window and display capture, global shortcuts, the
tray (a menu-bar item) and read on press. The overlay itself (the AppKit backend of the surface API) and the app's
wiring are separate work; "What `crates/app` must call" lists what the app needs.

**Status: built, unit-tested on Linux (the platform-free halves) and clippy-clean in a native build on the Mac.
Nothing has run on a Mac yet**: the test Mac's session was locked for the whole of this work, and nothing is tested
on a locked session (agent-notes/machines.md "Mac test machine"). "Runs left on the Mac" lists the exact steps.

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
  process out explicitly, because `sharingType = .none` is not enough: ScreenCaptureKit records such windows anyway on
  macOS 15 and later (research_notes, "Real time screen translator design", screen_capture.md). The filter excludes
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
- **Option alone is refused.** macOS 15 and later answer `eventInternalErr` (-9868) for a combination whose only
  modifiers are Option or Option-Shift, on purpose, to keep key loggers from seeing typed characters (an Apple
  engineer on the Apple Developer Forums, thread 763878, "Using RegisterEventHotkey with option and shift modifiers
  doesn't working anymore"). That key gets the sentence "can't be a shortcut: macOS 15 and later refuse Option and
  Option-Shift alone; add Control or Command".
- **Default shortcuts on macOS** (`iwr_store::settings::DEFAULT_HOTKEYS_MACOS`): Control-Shift with the same letters
  (A, H, R, S, P) instead of Option-Shift, since Option-Shift is refused and Control-Option is VoiceOver's
  modifier. Whether they register on macOS 26 is one of the Mac runs left.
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
| Capture maths: scales, display choice, pixel sizes, window and display geometry, handles, `CMTime`, frame times, frame interval, which windows are pickable, the filter rebuild limiter | `cargo test -p iwr-capture --lib -- macos_maths` on Linux | 11 passed |
| Key mapping to Carbon modifiers and key codes; registration outcomes (taken, kept by macOS, a macOS shortcut, Option and Option-Shift refused but not Shift alone, any other refusal leaving the other keys bound) with a fake registrar; press filtering (keys, auto-repeat, other apps, clicks through an overlay); handles; the menu | `cargo test -p iwr-bus --lib` on Linux | 56 passed |
| The macOS code compiles and passes clippy | `cargo clippy -p iwr-capture -p iwr-bus --lib --target aarch64-apple-darwin -- -D warnings`, `cargo clippy -p iwr-bus --all-targets --target aarch64-apple-darwin -- -D warnings`, `cargo clippy -p iwr-capture-probe --target aarch64-apple-darwin -- -D warnings` | clean |
| The macOS defaults are the Linux ones with Control-Shift for Option-Shift | `cargo test -p iwr-store --lib settings` on Linux | passed |
| Linux and Windows unchanged | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test -p iwr-capture -p iwr-bus -p iwr-pipeline -p iwr-store`, `.#windows` `cargo check --workspace --all-targets --target x86_64-pc-windows-gnu`, `cargo deny check`, `scripts/notices.sh --check`, `scripts/packaging/flatpak-sources-check.sh` (after regenerating `cargo-sources.json`: seven new objc2 crates, nothing else changed) | all pass |
| Native build on the Mac (compile only: its session was locked, so no test binary ran) | `scripts/mac/sync.sh run clippy -p iwr-capture -p iwr-bus -p iwr-pipeline -p iwr-store -p iwr-capture-probe --all-targets -- -D warnings`, then `scripts/mac/sync.sh run test --no-run` for the same crates | clippy clean (only the vendored `ort-sys` build-script warning); every test binary builds |

## Runs left on the Mac

Tools for them are committed: `tools/capture-probe/src/mac.rs` (a test game, `list`, `displays`, `window`, `output`)
and `crates/bus/examples/mac_platform_probe.rs` (hotkeys, the second provider, the menu-bar item, presses).

First, before the steps below: `mac_platform_probe` asks for Option+F13 and Option+Shift+F14 (its `option_keys`
line) and records how macOS 26 refuses them. The sentence for this refusal is keyed on `eventInternalErr` (-9868), which the forum
thread reports for macOS 15; if macOS 26 answers otherwise, change `machotkey::INTERNAL` handling to match.

1. `scripts/mac/sync.sh test -p iwr-capture -p iwr-bus -p iwr-pipeline`: the unit tests (they build already).
2. From a Runner app with Screen Recording (agent-notes/machines.md "Mac test machine", "Privacy grants"):
   `iwr-capture-probe game --script --overlay hidden &`, then `iwr-capture-probe window --title "GAME mac" --secs 12
   --out <dir>`: frame size 2x the points, centre 40,120,200, strip 10,20,40, no orange 255,128,0; geometry following
   the move at 3 s, the resize at 5 s, `None` at 7 s and back at 9 s; timestamps between start and arrival.
3. `iwr-capture-probe game --overlay hidden --self-capture`: a display capture from the process that owns the panel;
   `self_capture.orange` must be false and `excludes_overlays` true (the overlay exclusion). Then `output` from a
   second process over the game with `--overlay hidden`: the panel, another process's `sharingType = .none` window,
   shows or not (records what macOS 26 does with `.none`).
4. Without Screen Recording (a fresh Runner): `window` fails with `NO_PERMISSION`.
5. `mac_platform_probe --secs 30 --press cg:<game>`: also register the five macOS defaults (Control-Shift A, H, R, S, P)
   and check none comes back keyless; three keys registered, the second provider told the key is
   held; the menu-bar item's rect and menu, the posted click and menu items logged as actions; keys pressed on the
   Mac (or injected by a Runner with Accessibility) logged as hot keys with `hold-peek:released`; Return in the game
   logged as a press with Input Monitoring, only clicks without it (and the note).
6. Screenshots of the menu bar item and its menu, only the test's windows visible, under
   `docs/verification/phase4/platform/`.

## Not checked

Everything that needs a Mac: none of the macOS code has run. In particular: whether ScreenCaptureKit's window
capture includes a title bar exactly as described, whether clicks reach a listen-only tap without Input Monitoring
on macOS 26, whether the annotated tap's target pid is the game for keys typed into it, and how the 5 s main-thread
timeout behaves in the real app. Also: whether ScreenCaptureKit lists iwannaread in `SCShareableContent.applications`
(else the per-window filter is used), that a display capture from the app never shows its own overlay, and that the
Control-Shift defaults register on macOS 26. The Control-Shift defaults take Control-Shift-A, H and P (and the other two) from text fields in other
apps while iwannaread runs: Cocoa binds Control-Shift-A to select to the start of the line, and similar; the user can
rebind them in Settings.
