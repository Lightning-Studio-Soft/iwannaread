# `iwannaread run` on macOS

Status, 2026-12-20: built and tested. `iwannaread run` works on macOS as on Linux and Windows. The last full run on a Mac passed 93 of 93 checks, with a median latency of 666 ms. It ran on 4743d775, before this branch was rebased onto `main` (that commit is 0e56f622 after the rebase). Since that run, the rebase brought in #17 and #18, and this branch added the setup fixes 770a6ad6 and 7ade0e4d. Those touch code the run exercises (the setup, `crates/app/build.rs`), so a run on the rebased tree is still to come; the Mac's session was locked. Evidence: [`docs/verification/phase4/app-macos/`](../verification/phase4/app-macos/) (`results.jsonl`, `run.log`, `latency.txt`, screenshots of what a person sees). The run greys out what lies outside the test's windows, but in shots 13 and 15 another app's window showed through the bar's blurred background. That band was blurred after the run (see "What the screenshots show").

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

`run-e2e.sh` takes the Mac's lock file, refuses a locked or unknown session, keeps the display awake only while it runs, and starts `scripts/mac/run-e2e-scenario.sh` as a child of the test-runner app, which holds the Screen Recording and event-posting grants. Clicks and keys go only to the test's own apps (`--expect` and `--front` guards). The run never clicks the menu bar: the menu-bar item is chosen through the test hook `IWR_TRAY_TEST`, which runs the same code as a click. With the game, the run opens plain panels of its own on the first screen, around the game's window and never over it (`scripts/mac/backdrop.swift`). A see-through bar outside the window then shows them in its shots, not the person's windows, and a click that misses the game lands on them. They never take the keyboard, and cleanup closes them. Each part starts with no settings file and puts back the one that was there. The results come back to `.cache/mac/run-e2e/<name>/`.

- **main**: the game (`tools/minigames` `iwr-novel`) and `iwannaread run --window GAME-NOVEL`. It covers: the first line read and translated by OPUS-MT, clicks through to the game, Control+Shift hotkeys, the menu-bar item, Settings and the setup sheet taking and giving back the keyboard, the area picker, in place, the game minimised for 6 s, the phone view, pause, resume, toggle, peek, read on press with Enter and with a click, quit, and latency with `sysctl -n vm.loadavg`.
- **finder**: a bundle started with `open`, the way Finder starts it, with no grants of its own. It checks the working directory `/`, the log in `~/Library/Logs/iwannaread`, the setup with its permission step, its end (the click on the game's window, skipped with a right click, after which the setup is saved as finished), the Screen Recording sentence and button, the note under read on press, that opening it again shows Settings and starts no second copy, and the quit event. The "Ask macOS to allow it" button is never pressed.
- **fresh**: a copy of the program run from outside the checkout with empty models and llama.cpp folders. It covers the first-start download with its notice, Local AI's server download shown in Settings, Ready on Hy-MT3 1.8B, a line translated by it, the Open panel with a typed path, and that quitting leaves no llama-server.

## The last full run (4743d775 before the rebase, 0e56f622 after it; 93 of 93)

Mac: macOS 26.6 (25G72), Apple M5 with 10 cores, one screen of 1710x1107 points at scale 2. Release build of the committed tree. Command: `scripts/mac/run-e2e.sh r10 main,finder,fresh`.

- **Latency**, from the game finishing a line to the overlay presenting its translation: median 666 ms over 12 lines, `[2014,680,657,646,650,642,666,642,460,3450,949,688]` ms ([`latency.txt`](../verification/phase4/app-macos/latency.txt)). The first line is cold (2014 ms). 460 ms was the picker reading a line again. 3450 ms was a line typed while reading was paused, timed until reading resumed. Load (`vm.loadavg`) was { 11.45 6.43 4.63 } at the start and { 12.30 7.45 5.12 } at the end of the main part. The two runs before had medians of 647 ms (load about 5) and 656 ms (load about 6).
- **Local AI**: Hy-MT3 1.8B (Q4_K_M) through the app's own llama-server translated a line in 337 ms.

| Claim | Checks in `results.jsonl` | Screenshot |
|---|---|---|
| The first line is read and translated by OPUS-MT, in a subtitle bar over the game | the app captures the game; the first line is translated | [00-game-only](../verification/phase4/app-macos/00-game-only.png) (before), [01-first-line](../verification/phase4/app-macos/01-first-line.png) |
| Clicks go through the bar to the game, and each new line is translated | 6 of 6 clicks | [02-after-clicks](../verification/phase4/app-macos/02-after-clicks.png) |
| Control+Shift hotkeys and the menu-bar item | Arrange by hotkey; the menu-bar item has a place in the menu bar and opens Arrange (test hook, no click) | [03-arrange-by-hotkey](../verification/phase4/app-macos/03-arrange-by-hotkey.png) |
| Settings and the setup sheet take the keyboard after a click and give it back | a click gives it the keyboard; Escape closes it; the game has the keyboard again | [05-settings](../verification/phase4/app-macos/05-settings.png), [06-setup](../verification/phase4/app-macos/06-setup.png) |
| The area picker and in place | the picker shows blocks; a block is selected; in place is translated | [07-picker](../verification/phase4/app-macos/07-picker.png), [08-picker-selected](../verification/phase4/app-macos/08-picker-selected.png), [09-in-place](../verification/phase4/app-macos/09-in-place.png) |
| A minimised game: the right message, and the area comes back | away after 2001 ms; the message; the area is back over the text and the next line is translated | [10-game-minimised](../verification/phase4/app-macos/10-game-minimised.png) |
| Phone view, pause, resume, toggle, peek, `ctl`, read on press with Enter and with a click, quit | one check each | none |
| Started like Finder starts it: working directory `/`, the log, the setup's permission step (shot 11 is from before 770a6ad6 and shows the portal's page; see below), the Screen Recording sentence and button, the note under read on press, a second open shows Settings, the quit event | finder part | [11-finder-setup-permission](../verification/phase4/app-macos/11-finder-setup-permission.png), [12-finder-no-screen-recording](../verification/phase4/app-macos/12-finder-no-screen-recording.png) |
| First start downloads the models with a notice; Local AI downloads its server, gets to Ready and translates | fresh part: models in 5 s; "Downloading llama.cpp's server: 2 of 18 MB…"; Ready; its server is the app's child; a line by Local AI | [13-download-notice](../verification/phase4/app-macos/13-download-notice.png), [14-settings-local-ai](../verification/phase4/app-macos/14-settings-local-ai.png), [15-local-ai](../verification/phase4/app-macos/15-local-ai.png) |
| The Open panel takes a typed path and chooses the model | the Open panel opens; a typed path chooses the model; Local AI is Ready on it | [16-open-panel](../verification/phase4/app-macos/16-open-panel.png), [17-open-panel-file-chosen](../verification/phase4/app-macos/17-open-panel-file-chosen.png) |
| Nothing is left running, and there is no panic | no llama-server after quit; no panic | none |

What the screenshots show beyond the checks:

- 03: the bar runs past the right edge of the picture. The shot is cut to the game's window, and the bar is wider than the window there. It is not a drawing fault.
- 11 shows the desktop portal's page ("Your desktop will ask … Share or OK") on a Mac. That is the bug "A setup opened again showed the portal's page" below. The shot was taken before the fix (770a6ad6). The finder part has not been run again since, because the Mac's session was locked. With the fix, this step should say "Allow Screen Recording", as shot 12's sentence does.
- 07: the picker also marks the game's title bar ("GAME-NOVEL") as a block. It is part of the captured window, so it is read as text.
- 07 and 09: the dialogue line's block stops at が, so in place translates 「うん。消印は三十年前。でも、まだ封が and leaves 開いてない」 in Japanese. The text detector splits the line there. This is how the picker and OCR behave, not something specific to the Mac.
- 13 and 15 are shots of the bar alone. The fresh app has no saved place for the game, so its bar sits below the game's window (at 353,868 here), and the shot is taken where the bar is. The bar's background blurs what is behind it. That was the desktop and, along the top, another app's window: a list row reading "Purple" with a coloured dot, most likely Finder's list of tags. It was not the test's window, so the top 58 pixels of both PNGs were blurred after the run, and the drag handle is blurred with them. Since that run, the script puts plain dark panels of its own around the game's window (`scripts/mac/backdrop.swift`, started with the game), so a bar outside the window blurs those panels and no other app's window. No run has used them yet.
- 00 to 12, 14, 16 and 17 show no other app's window. The game shots are cut to the game's window, the sheets are opaque, and the Open panel's shots grey out everything beside the panel. Shot 10's bar is opaque.
- 16: the Open panel starts in the test's own checkout folder, and the panel's left part is greyed out.

Where to look in the run: one earlier run of the same tree (r9) failed 10 of the fresh part's checks because the Mac could not reach huggingface.co for 75 s ("could not connect to any download source; are you offline?"). The app said so, and the run after it passed. The main and finder parts passed in both runs.

## Bugs found and fixed

- **A minimised game lost its area** (5a09e3d0). macOS slides a window it minimises down to the Dock, and it reports the displays as changed on the way. The overlay kept the area on the screen, which was right, but it also saved that pushed-in place as the area's place in the game's window. After a restore the area sat at the screen's edge, beside the text. Now, when the overlay pushes the area back on screen without the person moving it, the area's saved place in the game's window is kept. The same thing could happen on Linux when outputs change while a game's window is partly off the screen. `scripts/e2e/overlay.sh` step 14, on nested sway, moves the window off the screen, changes the output, and brings the window back. With the fix it passes 60 of 60. With the fix taken out, `the_area_is_back_at_its_place_in_the_window` fails and the rest pass.
- **A minimised game was described wrongly** (3b99b5d6). On Windows and macOS the bar said "Your desktop does not say where the game's window is". There, no place means the window is minimised, hidden or closed. It now says so, keeps what was set up over the game, and puts it back when the window returns. Linux keeps its sentence. Covered by unit tests in `crates/pipeline/src/capture.rs` and `setup_flow.rs`.
- **Three Local AI tests expected a PC's words on a Mac** (1fa08de9). The app says "this Mac" there and never asks for a graphics card.
- **A test-script mistake clicked a menu-bar item that was not the app's.** An earlier version looked for a new item in the menu bar and clicked one. It was macOS's own screen-recording indicator, and the click took the keyboard from the game for about a minute. The step is gone, and the run now uses the test hook. As far as the logs show, no setting changed.
- **The Open panel in the script.** A synthetic "/" does not open the panel's go-to field, and Return in its file list does not press the default button. The script opens the field with Command+Shift+G, types the resolved path, and clicks "Use this model" after a guard checks that the panel is frontmost.
- **A setup opened again showed the portal's page** (770a6ad6, 7ade0e4d). Only the first start detected what the system asks before a window can be read. `ctl setup` reopened the setup with the stored form's guess, the desktop portal, so it showed "Your desktop will ask" with a sketch of the portal's dialog, and it skipped the click on the game's window. Every way into the setup now goes through `SettingsForm::open_setup`, which detects the capture and the Screen Recording permission when the setup opens. The unit test `a_reopened_setup_asks_what_this_system_asks` fails without it (left: Portal, right: Compositor). Since 7ade0e4d the form's `wizard` is private to the settings module, so the old line in the `ctl setup` handler, `self.form.wizard = Some(Step::Welcome)`, no longer compiles. Putting it back fails with `error[E0616]: field wizard of struct SettingsForm is private`, which was tried once.
- **Windows showed the portal's page too** (770a6ad6; on `main` since Windows support landed). `CaptureAsk::detect()` had no Windows case. Windows lets an app capture a window without asking, so there is now a `CaptureAsk::Windows`. Its page is "Nothing to allow", and the setup asks for the click on the game's window, as on X11. It is its own case rather than `Compositor`, because that case's words name a compositor. Linux detection is unchanged. Tests: `each_capture_has_its_permission_page_and_window_click` on every system, and `windows_asks_nothing_and_the_game_window_is_clicked`, which runs only on Windows. CI's Wine step does not test the app crate, so since 7ade0e4d the `native` job runs the setup's three capture tests on windows-2025 and macos-26 ("The setup's capture tests": `cargo test -p iwannaread --bins -- what_this_system_asks windows_asks_nothing each_capture_has`). It adds a test build of the app crate and its two dev-dependencies, `iced_test` and `tempfile`; the other crates are already built by the step before. That has not run on a runner yet, so its time is not measured. The job runs when a changed file in a native crate has a platform `cfg`, which `settings.rs` has (`scripts/ci/changes_test.sh` checks it), and always in the merge queue.
- **Quitting during the first setup skipped the setup at the next start.** PR #18 fixed it on `main` (`setup_complete` in the settings), and this branch now sits on it. Both ways into the setup go through `open_setup`, and #18 still saves `setup_complete = false` on a first start and sets it again at every end of the setup. `scripts/e2e/setup-resume.sh` passes 11 of 11 on the rebased tree (dc64bc23).

## Linux, Windows and the gates

- On the rebased tree (dc64bc23), the AGENTS.md gates pass: fmt, workspace clippy, workspace tests (1028 passed, 13 ignored), `cargo deny`, notices, Flatpak sources, and the Windows `cargo check`. On the Mac, workspace clippy with `-D warnings` and `cargo test --workspace` pass: 901 passed, 14 ignored. `scripts/e2e/setup-resume.sh` on nested sway passes 11 of 11.
- After 7ade0e4d (the private `wizard`, the CI step) the same gates pass again: Linux 1028 passed, 13 ignored; Mac 901 passed, 14 ignored; the Windows `cargo check` too, which compiles the Windows-only test. `scripts/ci/changes_test.sh` passes 248 checks.
- Text a person reads on Linux is unchanged, so no Linux screenshots are needed. The minimised-game sentence changed on Windows too. `scripts/windows/run-e2e.ps1` has a minimise step for it, which has not run.

## Not checked

- A real click on the menu-bar item. The run uses the test hook instead.
- The prompt behind "Ask macOS to allow it", and the Input Monitoring prompt. Clicking either is the person's to do.
- Opening the app from Finder with a real double click. The run uses `open`, which starts an app the same way.
- An `.app` bundle. None is built yet; the table above says what it needs.
- Other Macs, more than one screen, Intel Macs.
- A full run on the rebased tree, which would also retake shot 11 with the Mac's page. The Mac's session was locked for every try.
- The Windows minimise step, and the Windows setup's new page on a real PC. The Windows PC refused SSH. The unit tests above are the evidence, and the Windows-only one runs only once CI's `native` job runs on a runner.
