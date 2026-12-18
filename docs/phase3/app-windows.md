# `iwannaread run` on Windows

Status, 2026-12-18: `iwannaread run` builds and runs on Windows. It picks a game window, captures it, reads its Japanese, translates offline with OPUS-MT, and shows the result over the game while clicks go through. The last full run on a Windows 11 PC passed 47 of 51 checks. The four failures are the tray check and the picker check: in that run the test script had a bug in each. Both are fixed in `scripts/windows/run-e2e.ps1`, but the fixed script has not run on the PC yet ("Not checked" below).

## What changed in the app

- `run`, `download-models`, the setup sheet, Settings, the area picker, profiles and the phone view are built on Windows (`crates/app/src/main.rs`). Only macOS still refuses `run` (exit 3) until its AppKit backend exists.
- Capture: `--window` and the window picker use Windows.Graphics.Capture, with DXGI for a monitor (`iwr_capture`'s Windows backend). The overlay has `WDA_EXCLUDEFROMCAPTURE`, so `excludes_overlays` is true. The overlay is placed with the capture's geometry, and OCR boxes are mapped with `Frame::to_logical`.
- OCR runs on the CPU. GPU OCR is Linux-only, and Settings says so.
- `download-models` and the first-run notice start as child processes with `CREATE_NO_WINDOW` (`crates/app/src/first_run.rs`).
- Tray: the Windows tray icon starts with `run` (`crates/app/src/shell.rs`).
- Hotkeys: `detect_provider` returns the RegisterHotKey provider. A key another program holds is listed in Settings with the provider's own sentence and a hint to bind `iwannaread ctl <verb>` instead.
- Local AI: a missing llama-server is no longer a blocker when the release has a server build for this platform. Settings says the first start downloads it, and the status line shows the download's progress.
- Paths come from `dirs`: settings in `%APPDATA%\iwannaread`, models and data in `%LOCALAPPDATA%\iwannaread`. ONNX Runtime is `onnxruntime.dll` next to the exe.

What does not work yet: there is no file chooser off Linux (Local AI's "Choose a model file" is hidden). Capture cards are read on Linux only, and the app says so. The app does not restart itself when the desktop compositor is lost. The exe is a console program, so a launch from Explorer opens a console window.

## The end-to-end run

Commands, run from Linux, take the PC's lock and use the guarded session harness. The run refuses to start while someone uses the desktop or a window that is not the test's covers the monitor.

```sh
W32E_PROFILE=release scripts/windows/run-e2e.sh <out dir>   # builds, stages, runs, fetches, checks
```

`scripts/windows/run-e2e.sh` builds `iwannaread`, `iwr-stimulus` and `iwr-w32-probe` on the PC, one cargo process at a time with `-j 8`. It stages them with `onnxruntime.dll` and a CJK font, then runs `scripts/windows/run-e2e.ps1` on the signed-in desktop. Afterwards it fetches the logs with home paths and hosts redacted, and checks that nothing is left running. The script backs up the app's settings folder and restores it, and removes only what the run created.

Machine: Windows 11 Home (build 26300), a 16-core desktop CPU, an NVIDIA GPU (the overlay's adapter is in `app.log`), a 3840x2160 monitor at 168 dpi with a second monitor beside it. The app was pinned to logical processors 0-3. Load at the start: CPU 100 %, processor queue 1, 21 GB free. Load at the end: CPU 17 %, 27 GB free. The desktop was in use by other programs during the run.

Evidence (run of 2026-12-18, release build, commit 836d314b plus the harness changes): [`docs/verification/phase3/app-windows/`](../verification/phase3/app-windows/). `checks.txt` lists every check, and the logs (`pipeline.jsonl`, `overlay.jsonl`, `app.log`, `game.jsonl`, `events.jsonl`) sit next to it.

| Claim | Result | Evidence |
|---|---|---|
| The game window is picked and captured (WGC, source window), and the capture excludes the overlay | pass | checks.txt; `capture_started` in pipeline.jsonl |
| A Japanese line is read and translated offline by OPUS-MT | pass: 「雨がやっと止んだね。川沿いを歩いて帰ろうか？」 became "It's finally stopped raining. Shall we walk along the river?". Every translation came from opus-mt or the translation memory | [01-first-line.png](../verification/phase3/app-windows/01-first-line.png), pipeline.jsonl |
| The overlay sits over the game on the game's monitor (win32 backend) | pass: the panel at logical (411, 585) 1372x168, inside the 2194x1234 logical output, above the dialogue box | 01-first-line.png, checks.txt |
| Clicks reach the game, including a click on the translation itself, and focus never moves | pass: 4 of 4 clicks advanced the game; the overlay got no pointer press and no key over the whole run | checks.txt, game.jsonl |
| A hotkey works | pass: Alt+Shift+A switches to Arrange and back (provider `windows-registerhotkey`, all keys bound) | checks.txt, app.log |
| The tray menu opens Settings | **not proven**: the tray icon registered (`tray item registered` in app.log), but the test's window lookup passed an empty title instead of null and found nothing. Fixed in the script, not yet rerun | checks.txt, app.log |
| The setup sheet renders and closes | pass: `ctl setup` opens the welcome step; after a click on the sheet, Escape closes it | [06-setup.png](../verification/phase3/app-windows/06-setup.png) |
| The area picker | **partly**: `ctl select` opens it on both monitors and it detects 3 text blocks, but the test clicked below the text line, where no block was. Fixed in the script (it now clicks the line), not yet rerun | overlay.jsonl, pipeline.jsonl |
| `ctl` verbs | pass: pause, resume (the waiting line is translated), toggle, peek on and off, phone on and off (HTTP 200 on loopback), quit | checks.txt |
| Nothing left after quit | pass: no iwannaread and no llama-server process; the tray window is gone; the game is the foreground window again | checks.txt |
| Latency | median 556 ms from the game showing a line to the overlay presenting its translation (lines 2-6: 556, 553, 559, 664, 547 ms), release build, CPU OCR on 4 logical processors, CPU at 100 % from other work | latency.txt |

An earlier debug-build run measured a median of 1145 ms for the same path. All 7 of its failures were bugs in the test script, fixed before the run above:

- PowerShell 5.1 reads a script without a BOM as ANSI, so the Japanese check now runs on Linux with jq.
- A variable was shadowed by the `Check` helper's own variable.
- Windows gives the keyboard only to the program the user last gave input to, so a sheet opened by `ctl` from another process needs a click before Escape reaches it.
- The picker is now driven the way `scripts/e2e/area.sh` drives it.

## Linux and the cross-check

- These AGENTS.md gates pass: fmt, workspace clippy with `-D warnings`, workspace tests, `cargo deny`, `scripts/notices.sh --check`, `scripts/packaging/flatpak-sources-check.sh`, and `cargo check --workspace --all-targets --target x86_64-pc-windows-gnu`.
- Nested sway, on this branch and on `main` (each on its own displays, 160-163):
  - `scripts/e2e/overlay.sh` passes 56 of 56 on both.
  - `scripts/e2e/shell.sh` gives the same result on both: 25 checks pass, and the same five `profile_*` checks fail. That failure is on `main` too, not caused by this change.

## Not checked

- The tray menu and the picker's "Translate here" with the fixed script. The PC's desktop was in use for every later attempt, and the harness refuses to start then.
- A real click on the taskbar's tray icon. The test sends the menu's command to the icon's window instead.
- `download-models` with `CREATE_NO_WINDOW` on the PC: the models were already installed.
- The Local AI server download on Windows through `run`: the run used OPUS-MT.
- The Settings sheet's rendering on Windows. Its check depends on the tray check.
