# `iwannaread run` on macOS

Status, 2026-12-20: in progress. `iwannaread run` is built and runs on macOS as on Linux and Windows. The last full run on a Mac passed 85 of 91 checks (bc0a6439). Its six failures came from one app bug, two test-script mistakes, and a typed path in the Open panel that chose nothing. The bug and the two mistakes are fixed, with the bug's fix checked on Linux. The typed path was changed in the script, but whether that fixes it is not known yet. A full rerun on the Mac, which also commits the evidence to `docs/verification/phase4/app-macos/`, has not run yet because the Mac's session was locked. Until it runs, this report has no screenshots and its claims are not ticked anywhere.

## What changed in the app

- `run`, the setup sheet, Settings, the area picker, profiles, the phone view, `download-models` and Local AI are built on macOS (`crates/app/src/main.rs`, `shell.rs`). Capture is ScreenCaptureKit, the overlay the AppKit backend, hotkeys Carbon's, the menu-bar item an `NSStatusItem`, read on press a listen-only event tap ([platform.md](platform.md), [appkit-backend.md](appkit-backend.md)).
- **Screen Recording.** Without it macOS hides window titles, so the pipeline checks it before it looks for the window and sends `NeedsScreenRecording`. Settings opens by itself with the sentence and the button "Ask macOS to allow it" (`ctl setting screen-recording ask`; `ctl status` `screen_recording`). The setup has the same step.
- **Input Monitoring** is asked for only when a person turns read on press on. Without it clicks still read, and `PressWatch::note()` shows under the switch (`ctl status` `press_note`).
- **Words.** `iwr_core::words` picks a Mac's words: Keychain, menu bar, this Mac, Control+Shift. `settings.rs` `a_mac_reads_only_a_macs_words` renders every sheet and setup step with them and fails on a word of another system. **Nothing a person reads on Linux changed.**
- **A minimised game.** After 2 s without a place the bar said "Your desktop does not say where the game's window is". That holds on some Linux desktops only. On Windows and macOS it now says "The game's window is minimised, hidden or closed. Translations start again when it is back. If you closed it, quit the game or pick another window." An area set up over the game was dropped then; it is now kept and goes back over the window when that returns.
- **The Open panel** is our own `NSOpenPanel`: rfd's is modal and the backend runs its own event loop, so a modal panel would stop the overlay.

What does not work on macOS: capture cards (Linux only; the app says so) and GPU text recognition (it runs on the CPU).

## A start from Finder, and the later .app

A double click gives the program no arguments, the working directory `/`, stderr on `/dev/null` and no `DYLD_*` variables. `crates/app/src/mac.rs` and `build.rs` handle each, so a bundle only has to hold the files:

| In the bundle | Why |
|---|---|
| `Contents/MacOS/iwannaread` | the same program as in a terminal; in a bundle, no arguments means `run` |
| `Contents/Frameworks/libonnxruntime.1.dylib` | found by the program's rpath `@executable_path/../Frameworks` (or beside the program, outside a bundle) |
| `Contents/Resources/NotoSansCJK-Regular.ttc`, `-Bold.ttc` (optional) | the overlay's fonts; without them it uses the system's |
| `Contents/Info.plist` | `CFBundleIdentifier` `com.lightningstudiosoft.iwannaread`, `CFBundleExecutable` `iwannaread`, `LSUIElement` true (no Dock icon), `LSMinimumSystemVersion` 14.0 |

- The log goes to `~/Library/Logs/iwannaread/iwannaread.log`.
- Opening the app while it runs shows Settings and starts no second copy. The quit event macOS sends at log-out ends it like the menu's Quit.
- macOS keeps a permission by the bundle's identity and signature. An ad-hoc signature changes with each build, so a release needs the Developer ID signature, or people are asked again after every update.

Which app needs which permission: from a terminal, the terminal app needs them; from Finder, iwannaread itself does. Screen Recording is needed to read a game. Input Monitoring is needed only for keys in read on press. Hotkeys, the menu-bar item and the overlay need none.

## The end-to-end run

```sh
IWR_MAC_HOST=user@host scripts/mac/sync.sh run build --release -p iwannaread -p iwr-minigames -p iwr-bus --bins --examples
IWR_MAC_HOST=user@host scripts/mac/run-e2e.sh <name> [main,finder,fresh]
```

`run-e2e.sh` takes the Mac's lock file, refuses a locked or unknown session, keeps the display awake only while it runs, and starts `scripts/mac/run-e2e-scenario.sh` as a child of the test-runner app, which holds the Screen Recording and event-posting grants. Clicks and keys go only to the test's own apps (`--expect` and `--front` guards). The run never clicks the menu bar: the menu-bar item is chosen through the test hook `IWR_TRAY_TEST`, which runs the same code as a click. Each part starts with no settings file and puts back the one that was there. The results come back to `.cache/mac/run-e2e/<name>/`.

- **main**: the game (`tools/minigames` `iwr-novel`) and `iwannaread run --window GAME-NOVEL`. It covers: the first line read and translated by OPUS-MT, clicks through to the game, Control+Shift hotkeys, the menu-bar item, Settings and the setup sheet taking and giving back the keyboard, the area picker, in place, the game minimised for 6 s, the phone view, pause, resume, toggle, peek, read on press with Enter and with a click, quit, and latency with `sysctl -n vm.loadavg`.
- **finder**: a bundle started with `open`, the way Finder starts it, with no grants of its own. It checks the working directory `/`, the log in `~/Library/Logs/iwannaread`, the setup with its permission step, the Screen Recording sentence and button, the note under read on press, that opening it again shows Settings and starts no second copy, and the quit event. The "Ask macOS to allow it" button is never pressed.
- **fresh**: a copy of the program run from outside the checkout with empty models and llama.cpp folders. It covers the first-start download with its notice, Local AI's server download shown in Settings, Ready on Hy-MT3 1.8B, a line translated by it, the Open panel with a typed path, and that quitting leaves no llama-server.

## The last full run (bc0a6439, 85 of 91)

Mac: macOS 26.6 (25G72), Apple M5 with 10 cores, one screen of 1710x1107 points at scale 2. Release build.

- **Latency**, from the game finishing a line to the overlay presenting its translation: median 660 ms over 12 lines (629 to 1727 ms). Two lines were slow because of the steps around them: 61 s during the failed minimise step, and 3.3 s while reading was paused. Load (`vm.loadavg`) was { 9.04 4.54 4.33 } at the start and { 3.93 4.20 4.23 } at the end of the main part. An earlier run measured a median of 649 ms over 9 lines.
- **Passed**: all of these.
  - 6 of 6 clicks on the game advanced it, and each new line was translated.
  - The menu-bar item was at (1326, 1073, 38, 34), and choosing it opened Arrange.
  - Settings and the setup sheet took the keyboard after a click, Escape closed them, and the game got the keyboard back.
  - The picker selected the dialogue's text and translated it in place.
  - The minimised game was reported as away after 2001 ms, with the message quoted above.
  - The phone view, `ctl`, and read on press with Enter and with a click all worked.
  - The finder part worked: working directory `/`, the log, the setup, the two permission sentences (quoted in "What changed"), a second open, and the quit event.
  - Settings showed "Downloading llama.cpp's server: 2 of 18 MB…", Local AI was Ready on Hy-MT3 1.8B with llama-server as the app's child, and Hy-MT3 translated a line in 337 ms.
  - Nothing was left running, and the app logged no panic.
- **Failed, and fixed since**:
  - After the minimise, the area did not go back over the text, and the next line was not translated. This is an app bug, described below.
  - The finder part's second start showed no setup. This was the script: its first start had already saved settings, so the script now asks for the setup with `ctl setup`.
  - The fresh part downloaded nothing and showed no notice. This was the script: the program found the checkout's `.cache/models` above its working directory and its own path. It now runs a copy from outside the checkout.
  - A typed path in the Open panel chose no model. The path went through `..` and a hidden folder. The script now types the resolved path and records whether the panel is still up after each Return. Not confirmed yet.
- **Screenshots**: shot 15 showed Settings still over the game rather than the Local AI line, and shot 14 showed only the top of Settings. The script now closes Settings before shot 15 and scrolls Settings to Local AI for shot 14. The Open panel's shot showed file names from outside the test, so it is greyed further.

## Bugs found and fixed

- **A minimised game lost its area** (2588af39). macOS slides a window it minimises down to the Dock, and it reports the displays as changed on the way. The overlay kept the area on the screen, which was right, but it also saved that pushed-in place as the area's place in the game's window. After a restore the area sat at the screen's edge, beside the text. Now, when the overlay pushes the area back on screen without the person moving it, the area's saved place in the game's window is kept. The same thing could happen on Linux when outputs change while a game's window is partly off the screen. `scripts/e2e/overlay.sh` step 14, on nested sway, moves the window off the screen, changes the output, and brings the window back. With the fix it passes 60 of 60. With the fix taken out, `the_area_is_back_at_its_place_in_the_window` fails and the rest pass.
- **A minimised game was described wrongly** (bb0832fc). On Windows and macOS the bar said "Your desktop does not say where the game's window is". There, no place means the window is minimised, hidden or closed. It now says so, keeps what was set up over the game, and puts it back when the window returns. Linux keeps its sentence. Covered by unit tests in `crates/pipeline/src/capture.rs` and `setup_flow.rs`.
- **Three Local AI tests expected a PC's words on a Mac** (62aaac33). The app says "this Mac" there and never asks for a graphics card.
- **A test-script mistake clicked a menu-bar item that was not the app's.** An earlier version looked for a new item in the menu bar and clicked one. It was macOS's own screen-recording indicator, and the click took the keyboard from the game for about a minute. The step is gone, and the run now uses the test hook. As far as the logs show, no setting changed.

## Linux, Windows and the gates

- The AGENTS.md gates pass at 62aaac33: fmt, workspace clippy, workspace tests (1017 passed, 13 ignored), `cargo deny`, notices, Flatpak sources, and the Windows `cargo check`. The commits after it change only test scripts.
- On the Mac at 62aaac33, workspace clippy with `-D warnings` and `cargo test --workspace` pass: 890 passed, 14 ignored.
- Text a person reads on Linux is unchanged, so no Linux screenshots are needed. The minimised-game sentence changed on Windows too. `scripts/windows/run-e2e.ps1` has a minimise step for it, which has not run.

## Not checked

- The full run with the fixes above, on the Mac (session locked).
- A real click on the menu-bar item. The run uses the test hook instead.
- The prompt behind "Ask macOS to allow it", and the Input Monitoring prompt. Clicking either is the person's to do.
- Opening the app from Finder with a real double click. The run uses `open`, which starts an app the same way.
- An `.app` bundle. None is built yet; the table above says what it needs.
- Other Macs, more than one screen, Intel Macs.
- The Windows minimise step.
