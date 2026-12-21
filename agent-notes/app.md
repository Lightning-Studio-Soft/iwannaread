# App and overlay
Read before working on the `iwannaread` binary, `ctl`, the overlay and its displays, Settings, first-run setup, themes, the picker, the tray or hotkeys.

## The binary and ctl

The binary: `iwannaread run` (overlay plus translation pipeline in one process; options in `crates/app/src/run.rs`), `iwannaread overlay [--panel X,Y,W,H] [--log FILE] [--output NAME]` (the overlay alone, driven by `ctl`), `iwannaread probe` (which backend would be used and why), and `iwannaread ctl <verb>`; the full verb list is in `crates/app/src/main.rs`. The main ones:
- modes: `arrange`, `read`, `toggle`, `status`, `quit`, `settings`;
- placement: `move X Y`, `panel X Y W H`, `nudge DX DY`, `grid C R`, `over-source`, `anchor stay|follow|cover`;
- text: `line GEN SRC [SPK]`, `delta GEN T`, `done GEN`, `error MSG`;
- area mode: `select` (open the picker), `area X Y W H [subtitle|in-place|copy]`, `display subtitle|in-place|copy`, `clear-area`, `frame PNG`;
- a console through a capture card: `external W H` / `external off` (areas, blocks and frames in frame pixels; see "Displays");
- settings: `settings` (open the sheet), `setting KEY VALUE` (e.g. `theme sakura`, `background solid`, `display in-place`, `source pc|console`, `card /dev/videoN`, `phone on|off`);
- anything else: `json '<command>'`, e.g. `{"cmd":"blocks",...}` and `{"cmd":"candidates",...}`.

`ctl status` reports everything tests assert on, including where the Arrange toolbar and the picker's action bar are, so e2e scripts click the real buttons.

On Windows the binary is two files. `iwannaread.exe` is a GUI program (no console from Explorer, a shortcut or the tray; "`run` on Windows"). `iwannaread.com` is its console launcher (`crates/cli`, built as `iwannaread-cli.exe` and renamed when staged or packaged): typed as `iwannaread` at a cmd or PowerShell prompt, `.com` wins over `.exe` (PATHEXT), and it starts `iwannaread.exe` from its own folder with the same arguments and standard handles, waits, and exits with the app's code (the `devenv.com` pattern). Without it an interactive prompt does not wait for the GUI exe and sets no `%ERRORLEVEL%` or `$LASTEXITCODE`. Ctrl+C reaches the app too (it attaches to the launcher's console); the launcher ignores it and keeps waiting. Ship both files side by side; scripts that need an exit code call `iwannaread.com` (the run e2e checks it from a console: part 9c of `scripts/windows/run-e2e.ps1`).

## Displays

Translations show as a subtitle bar, **in place** (every block of the picked area drawn over its original, same rect, with fitted text), or as a **translated copy** (the area's picture plus blocks, in a movable panel, on another monitor when there is one). In place requires a capture source that excludes the overlay: window capture (ext-image-copy-capture toplevel source, or a portal window stream). An output capture would read our own text.

## External sources

A console through a capture card, `iwannaread run --capture card:/dev/videoN`; [`docs/phase2/external-source.md`](../docs/phase2/external-source.md):
- The picture is not on this screen, so "in place" becomes a **mirror**: the frame's picture with blocks in place, in a panel that fits the frame's aspect into 80% of the monitor.
- The pipeline sends `External { width, height }` instead of `GameRect`, sends no `SourceRect`, and hands the overlay whole frames, so the mirror and the picker can crop any area.
- The picker draws on the mirror and maps the pick back to frame pixels.
- Never guess the device: the user's webcam is also a V4L2 device. Never open `/dev/video0`–`1` on a development machine: they are usually its webcam.
- Never show video as `image::Handle`s: agent-notes/iced.md "iced fork gotchas".

## App shell

- The app id is `com.lightningstudiosoft.iwannaread` (`crate::shell::APP_ID`); packages must install `<APP_ID>.desktop` for the GlobalShortcuts portal.
- The tray and hotkeys only send commands into the overlay's input channel, shared with the in-process pipeline (`overlay::Pipe`). `IWR_NO_TRAY=1` / `IWR_NO_HOTKEYS=1` turn them off; set `IWR_NO_HOTKEYS=1` in tests to skip the 5 s portal timeout on private buses.
- Settings live in `$XDG_CONFIG_HOME/iwannaread/config.toml` (iwr-store) and are saved on every change; `ctl setting KEY VALUE` changes one.
- `scripts/e2e/shell.sh` tests the tray in waybar on headless sway. Portal facts for GlobalShortcuts: agent-notes/capture.md "GlobalShortcuts and other portal facts".
- **Windows hotkeys and tray** (`crates/bus/src/winhotkey.rs`, `tray/windows.rs`; report `docs/phase3/hotkeys-tray.md`): `RegisterHotKey` and `Shell_NotifyIcon`, each on a thread with its own message loop. A key another program holds, or that Windows refuses with any other error, comes back keyless (`WindowsHotkeys::held()` says why) with the others bound, as on X11 (a key the keyboard lacks, or a grab the server errors on, is the same there); a session with no desktop (SSH, a service) gives `HotkeyError::Unavailable` (error 1459), so a hotkey test run over SSH skips. `hold-` keys report their release by polling `GetAsyncKeyState`. Windows 11 puts a new tray icon in the overflow flyout, so a screenshot of its `Shell_NotifyIconGetRect` shows the chevron; prove the icon with the shell's return values. The PC run: `scripts/windows/hotkeys-tray.sh` (agent-notes/wine.md "Native MSVC builds and tests on the Windows PC").

## Closing

The overlay never has the keyboard, so Alt+F4 and Escape cannot reach it. A copy or mirror has a close mark (`close_button` in `ctl status`), every Arrange toolbar and the top of Settings have Quit, and the tray has Quit (`scripts/e2e/close.sh`). A double click on the grip toggles Fill screen (`filled`: the whole monitor, at the frame's aspect).

## A lost compositor

**A lost compositor is not fatal:** the vendored layershellev/iced_layershell return `Error::ConnectionLost` (patch `0002`), and `run`/`overlay` wait for the socket and start themselves again, at most 5 times in a row (`IWR_RECONNECTS`; a run that lasted 3 minutes, `STEADY_RUN` in `main.rs`, starts the count again) (`scripts/e2e/compositor-restart.sh`).

## The layout handler

**Never call `update(Message::Layout(..))` from the layout handler:** a profile can wait for the game, and that recursion overflowed the stack at start (`layout_changed`).

## The area reaches the pipeline

The pipeline's area is in global coordinates, so every change of `self.area` must reach it. `Overlay::update` calls `sync_pipeline_area` after each message: it sends the area and display when they differ from what `emit_area` last sent, and waits while a drag is under way (one send at drag end). Don't add `emit_area` calls on new paths; just change `self.area`. A user move of the in-place area keeps its blocks at their screen place (`set_active_rect`); a moved game window takes them along (`GameRect`). Evidence: `scripts/e2e/area-sync.sh`.

## Card trouble in the overlay

`CardTrouble` shows a badge and, with `usb_power`, opens Settings at the Fix button. The fix runs `pkexec` (in the Flatpak, `flatpak-spawn --host pkexec`, permission `--talk-name=org.freedesktop.Flatpak`); the overlay draws nothing while the prompt is open, or the prompt opens under the mirror. KDE's agent exits 127 on Cancel.
- **Tests put a fake `pkexec` first on `PATH`** (`card-trouble.sh`): the real one once reached the host's elevation service.
- The Fedora VM has a USB keyboard (`1-1`) to fix for real, through the KDE prompt (password `tester`).
- What the fix does on a real KDE desktop: agent-notes/machines.md "Real KDE desktops".

## `run` on Windows

`iwannaread run` and `download-models` work on Windows as on Linux (report: `docs/phase3/app-windows.md`). What differs:
- Capture is `iwr_capture`'s Windows backend (WGC of the picked window, `--capture output` the monitor, DXGI as the fallback); the Linux names (`portal`, `ext`, `x11`) and capture cards refuse with a sentence (`crates/pipeline/src/capture.rs`). OCR runs on the CPU (`run.rs` `gpu_ocr_here`: the GPU probe is Linux-only).
- `first_run::prepare` starts its `download-models` and notice children with `CREATE_NO_WINDOW`. The download tells the notice overlay its progress with `iwr_bus::control::send` from inside the downloader's tokio runtime: on Windows `send` makes its own runtime, so it moves to a thread of its own when called inside one (before that, the download panicked after its first file; test `send_works_inside_a_tokio_runtime`). ONNX Runtime is `onnxruntime.dll` next to the exe.
- Tray and hotkeys: `shell.rs` spawns the Windows tray and uses `detect_provider` (the Windows provider); keys another program holds come back as sentences from `HotkeyProvider::unavailable()`, carried in `OverlayInput::HotkeysKeyless(ids, sentences)` and shown in Settings instead of the KDE hint.
- Local AI: with no llama-server but a pinned build for this OS (`iwr_local_ai::runtime::asset()`), Settings does not block "Run by iwannaread"; it says the first start downloads the server, and shows `Manager::engine_progress()` while it does (`local_ai.rs` `engine_download_text`).
- The exe is a Windows GUI program (`windows_subsystem`, not for test builds), so Explorer opens no console; `console.rs` attaches to the parent's console, so its output shows in cmd or PowerShell. Exit codes and waiting come from the console launcher `iwannaread.com` ("The binary and ctl"); started directly, the GUI exe is not waited for by an interactive prompt. Every child it starts that is a console program needs `CREATE_NO_WINDOW` (first_run.rs, local-ai's server.rs).
- Read on press's Raw Input registration is per process: `winpress.rs` `Holder` gives each registration a generation, and only the current watcher's cleanup removes it (an old thread that outlives `Drop`'s 2 s wait would otherwise remove the new watcher's).
- "Choose a model file…" is rfd's Open dialog, owned by the settings sheet's `IwrLayerSheet` window (unowned, it opens under the topmost sheet); `ctl setting local-choose x` presses it. `ctl status`'s `local_ai` has `engine_progress` and `engine_download` while the server downloads; `settings_fields` has `local_line` and `local_buttons` where they show in the sheet (the e2e wheels Settings down to them; `iwr-w32-probe input` has `wheel N`), and `settings_line`, what Settings draws under Local AI. At full speed the server's 39 MB take about a second, so the e2e holds the download to 4 MB/s with the test hook `IWR_LLAMA_DOWNLOAD_PACE` (bytes a second, `iwr_local_ai::runtime::PACE_ENV`) to see Settings show it.
- Not yet: a lost compositor restart is Linux-only.
- The PC run: `scripts/windows/run-e2e.sh` (+ `run-e2e.ps1`), the guarded harness of `overlay-e2e.sh`; it pins the app to 4 logical processors and records the load.

## `run` on macOS

`iwannaread run` works on macOS (report: `docs/phase4/app-macos.md`; the platform pieces: `docs/phase4/platform.md`, the overlay: `docs/phase4/appkit-backend.md`). What differs:
- **Words.** What a person reads on a Mac says Keychain, menu bar, this Mac, Control+Shift: use `iwr_core::words` (`mac_or`, `this_pc`) for any text that names a system's thing. `settings.rs` `a_mac_reads_only_a_macs_words` renders every sheet and setup step with a Mac's words on any system and fails on another system's. Tests that compare text or goldens call `words::force_mac(Some(false))` first, or they fail on a Mac.
- **Screen Recording.** The pipeline checks it before it looks for the window (without it macOS hides window titles, so "no such window" would be the error) and sends `PipelineOutput::NeedsScreenRecording`; Settings opens with the sentence and "Ask macOS to allow it" (`ctl setting screen-recording ask`, `ctl status` `screen_recording`). The first press raises macOS's prompt, later ones open System Settings, because macOS asks only once for each app.
- **Input Monitoring** is asked for only when a person turns read on press on. Without it clicks still read, and `PressWatch::note()` is the hint under the switch (`ctl status` `press_note`).
- **A start from Finder** (`crates/app/src/mac.rs`) has no arguments, the working directory `/`, stderr on `/dev/null` and no `DYLD_*`: in a bundle no arguments means `run`, the log goes to `~/Library/Logs/iwannaread/iwannaread.log`, and ONNX Runtime is found by rpath (`build.rs`) next to the program or in `Contents/Frameworks`. Opening a running app again shows Settings; the quit event ends it like the menu's Quit.
- **The Open panel** is our own `NSOpenPanel`, not rfd's: rfd's is modal, and the AppKit backend runs its own event loop, so a modal panel would stop the overlay.
- The Mac run: `scripts/mac/run-e2e.sh` (agent-notes/testing.md "Commands").

## A second run hands over

When an overlay answers on the control socket, a second `iwannaread run` asks that one to open its settings and exits 0 (`main.rs`, `hand_over`); if it answers "did not answer within 2 s", the second run says so and exits 1, and still does not start. Control requests the socket gave up on are dropped by the overlay (`ReplyTo::is_expired`, logged as `control_expired`), never run late. Two `run`s in one test need two `IWR_CONTROL_SOCKET`s.

## First-run setup

`docs/phase2/setup.md`:
- `iwannaread run` with no `config.toml`, or one with `setup_complete = false`, opens it, and nothing is captured until it ends. **The file exists after the first step, so "no file" is not "never set up":** the overlay saves `setup_complete = false` with its first save and `setup_flow_done` (`overlay/setup_flow.rs`) clears it when the sheet, the window click and the area box are over (done, skipped or unplaceable); the key is absent in a finished file and in files from before it (read as done). `run::setup_needed` decides. `scripts/e2e/setup-resume.sh <display> <out>` quits mid-setup and checks the sheet returns, then finishes and checks it does not (evidence: `docs/verification/phase3/setup-resume/`). Every e2e that starts `run` with a fresh config must set `IWR_NO_SETUP=1`, or the setup sheet covers the screen and the pipeline never starts.
- Open it again with `ctl setup`; it detects again what the system asks (`SettingsForm::open_setup`, the only way to open it: `wizard` is private; `first_run` returns it closed). The permission step differs by system: the portal's page, "Nothing to allow" on X11, a capture-protocol compositor and Windows (then a click on the game's window), and on macOS "Allow Screen Recording" while the permission is missing. Its buttons are `ctl setting setup next|back|finish`, and `ctl status` reports `setup_step`. That includes `window` and `area` after the sheet on the PC path (click the game window, then the suggested box; `crates/app/src/overlay/setup_flow.rs`), so a first-run e2e must click a window or right-click to skip. `scripts/e2e/first-run.sh` drives the whole flow.
- `ctl setting preset visual-novel|game|manga|books|learning` applies a preset (`iwr_store::preset`) and restarts translating. Its region applies only when there is no `--region`.
- `ctl setting engine built-in|claude|local` switches the translator; the pipeline restarts with the saved engine.
- **`first-run.sh kde` runs inside the KDE VM** (`run.sh ssh 'IWR_LIVE_STATE=/tmp/fr-state bash /repo/scripts/e2e/first-run.sh kde 0 /tmp/fr-out'`, with the VM's `/repo` on the checkout under test). It answers KDE's portal dialog by clicking 504 px below its top. Time it only while the host's load is under about 30: at 70 the VM's CPUs starve, and the same run took 80–120 s.
- **e2e waits must re-read what they wait on.** `wait_until N test "$(countlog …)" -gt 0` works out the count once and spins to the timeout; wrap it in a function (`logged LOG EVENT [N]` in `first-run.sh`).
- **Under the portal the suggested box is drawn at the screen's 0,0**, because the window's position is unknown ("no window geometry"). The region read is right; only the drawn box is off.
- **On a first start, the global shortcuts wait for the setup's end**, and translating waits (at most 2 min) for KDE's shortcut dialog to be answered (`OverlayInput::HotkeysBound`). Otherwise the dialog opens under the sheet or the mirror.
- **"Online AI" takes an Anthropic or an OpenRouter key.** An `sk-or-` key switches the saved provider to `openrouter`.
- **Its model is the user's:** `advanced.anthropic_model` or `advanced.openrouter_model`, chosen in Settings → Engine → Model (suggestions plus any id), `ctl setting model ID`, or `run --model ID`. A model change restarts translating. `OpenAiCompatConfig::openrouter` adds the request settings measured for the model's family (`anthropic/`, `google/gemini`), and nothing for others. The live tests take `IWR_OPENROUTER_MODEL`.
- **A saved engine without its key never stops the app.** The built-in engine translates under a notice. An empty `Command::Error` clears the badge.
- **The built-in engine writes English only.** With another "Translate into" language the language row says so under the built-in engine (`SettingsForm::built_in_language_note`: choose Online AI or Local AI under Engine), and the pipeline shows the same limit in the overlay when it starts (`built_in_notice`). Only AI engines translate into es, pt, fr, de and ru (agent-notes/pipeline.md "Translation prompts").
- Models download on first use: agent-notes/packaging.md "Packaging: what to know".

## The overlay's graphics API

`crates/app/src/gpu.rs`:
- Where NVIDIA's driver is loaded, `run` and `overlay` first ask a hidden Vulkan surface for its alpha modes. With no transparent one, they set `WGPU_BACKEND=gl` before anything else starts, because an opaque-only surface paints the overlay black. NVIDIA's Wayland Vulkan has reported opaque only.
- `iwannaread probe` reports it under `gpu`.
- `IWR_GPU_PROBE=always|pretend-opaque|never` exists for tests; pretend-opaque forces the OpenGL path.
- wgpu's GL backend reports only `Opaque`, yet its EGL buffers keep alpha, so the overlay stays transparent there (overlay e2e on KWin: 53/53).
- **Never use `ICED_BACKEND=tiny-skia` for the overlay.** softbuffer presents without alpha, so the transparent overlay paints the game black.

## API keys in Settings

API keys typed in Settings go to the keyring off the UI thread (`overlay::off_thread`), and only the provider is logged. Test sessions have no Secret Service, so saving fails there with a message in the sheet. Keyring tests: agent-notes/testing.md "Keyring tests".

## Hugging Face in Settings

Under Local AI, the managed way has "Get a model from Hugging Face" (`settings_hf.rs`, state in `HfUi`, jobs in `hf.rs`). Downloads and sign-ins run on their own threads and publish into a global `Live` that the overlay copies into the form on `Message::Tick` (`hf_changed` / `hf_apply`); a finished download becomes the chosen model and starts the server. ctl keys: `hf-open`, `hf-search Q`, `hf-repo OWNER/NAME`, `hf-get QUANT`, `hf-cancel`, `hf-back`, `hf-token T`, `hf-signin`, `hf-signin-code`, `hf-signout`, `hf-remove NAME`; `ctl status` has an `hf` object (never a token). Remove deletes the model files and its manifest line, and clears the chosen model if it was that one. Details: agent-notes/pipeline.md "Local AI engine".

## Empty bar

Until a line, a speaker or a badge, the subtitle bar is not drawn and takes no clicks (`bar_hidden`). A test that needs the bar at start must give it text (`overlay --text`).

## The surface API

Open every surface through `iwr_surface` (docs/surface-api.md, ADR 0002), never with hand-built `NewLayerShellSettings`: build an `OverlaySurfaceSpec` (`translator_overlay`, `picker`, `settings_sheet`), then `Overlay::request_surface`, which runs `SurfaceBackend::check` and `layershell::new_surface`. A refused spec opens nothing and logs `surface_refused` in the overlay log. Input regions go through `layershell::input_region` (at most 8 rects). Outputs come from `layershell::outputs`; match them by `Output::id` (equal to the Wayland or RandR name on the built backends). `overlay::use_backend` returns an error for a backend this build lacks (Win32, AppKit), and `iwannaread probe` prints its capabilities as `surface`.

## The settings sheet

Settings open as a layer-shell sheet (`overlay::open_settings`), never as an `xdg_toplevel`: a toplevel opens behind a fullscreen game on sway and niri, and Hyprland tiles it and takes the game out of fullscreen. The daemon draws every window transparent, so the sheet paints its own opaque background (agent-notes/iced.md "iced fork gotchas").

**The sheet and the bar never overlap** (docs/phase2/sheet-overlap.md). Both are `overlay`-layer surfaces, so the compositor stacks them by the order they were mapped, and that order flips whenever the bar's surface is made after the sheet's (a hand-off to another monitor and back, a re-created surface, the first-run setup): the bar then covers the sheet, otherwise it is cut off under it. Never rely on the stacking. While a sheet is open on the bar's output (`Overlay::sheet_strip`, full height, its configured width) the bar and the translated copy are narrowed and moved to what is beside it (`keep_clear_of_sheet`, called at the end of `reposition`, `keep_visible` and `SetPanel`; `usable_in` makes the automatic placement and its wrap width use the free part), the surface's input rects are cut to it (`cut_by_sheet`, also Arrange's whole-surface region and the blur region), and `view` clips everything else (in-place text, outlines, Arrange chrome) to it (`beside_sheet`). `sheet_saved` puts the bar back when the sheet closes unless the user moved it meanwhile (`set_active_rect` forgets it), and no profile is saved while it holds. Test: `scripts/e2e/sheet-overlap.sh <sway|kwin> <display> <out> [WxH]` (geometry from `ctl status`, plus a pixel probe: the sheet's pixels with the bar showing equal those with the bar hidden). A new overlay drawing that is not part of the panel needs no extra work (the clip covers it), but one with its own input rect goes through `cut_by_sheet`.

On X11 the sheet (keyboard on demand) is an X window that mapping never focuses: a click focuses it and closing hands the focus back to the game (docs/phase2/x11-settings.md). Its text fields are below the fold at 800 px: tests scroll the sheet until `ctl status` reports `settings_fields.api_key` and `.model` (on-screen rects, sheet-local plus `settings_rect`), and read `api_key_chars` (never the key) and `model_entry`.

## The picker

**The picker takes the keyboard only over a capture card's mirror** (Esc cancels). For a window source it never does: a fullscreen game may minimise when it loses focus. Its hint pill moves only to stay clear of the selection: one that moved away from the pointer left its Cancel out of reach on the real-card PC. `ctl status` gives `picker_hints`.

## Themes

Themes (`docs/themes.md`): `iwr_ui::theme` holds the built-in themes and their WCAG test, `iwr_ui::sheet` the sheet's themed widgets, and `crate::themes` loads users' `themes/*.toml`. A theme recolours the chrome only; translated text stays white with its outline. A new built-in theme must pass `builtin_themes_meet_wcag_aa`. The sheet in every theme: `ICED_TEST_BACKEND=tiny-skia nix develop -c cargo test -p iwannaread sheet_in_every_theme` (goldens in `crates/app/tests/golden`).

## Auto-contrast

**Every translation reaches 4.5:1 against what is drawn behind it** (`iwr_ui::contrast`, `Overlay::block_ink`, `PanelStyle::readable_over`; docs/phase2/overlay-polish.md "Auto-contrast"). Blocks change ink first (the game's colour, then white or black) and raise the fill's opacity only when no ink reaches it; the bar keeps the theme's colours and raises its backplate.
- **Two opacities in `ctl status`:** `tint_alpha` is the tint before auto-contrast (the saved opacity on a solid bar, the blur's fixed tint otherwise); `backplate_alpha` is what was drawn, at least `tint_alpha`, higher over a light game. A test of the user's opacity setting reads `tint_alpha` and checks `backplate_alpha >= tint_alpha` (`shell.sh` `opacity_still_saved`, `overlay.sh` `tint_over_blur_light_or_hiding`); reading `backplate_alpha` for the saved value fails whenever the game behind is light.
- Blocks report `color` and `contrast`, the bar `panel_contrast` and `panel_colors`: the computed worst case, not a measurement. Blocks also report `backdrop` (`compositor`, `frame`, `solid`), `fill` and `fill_alpha` (the tint drawn, raised by auto-contrast).
- **Compositor blur counts only where the compositor says it blurs** (docs/phase2/blur.md). KWin 6.7 offers only `ext_background_effect_manager_v1`, effect loaded or not; its `capabilities` event is 1 while the blur effect is loaded, else 0. `iwannaread probe` shows `blur` (in use) and `blur_unused` (advertised, not blurring); the overlay follows changes while running (`compositor_blur` events in its log). The bar reports `panel_backdrop` and `backplate`. In place, textured blocks frost over the compositor's blur when it blurs, else our frame blur. Pixel-check any blur claim with `docs/verification/phase2/blur/probe.py` (`--bar` for the bar). To load KWin's blur in the VM: `dbus-send --session --print-reply --dest=org.kde.KWin /Effects org.kde.kwin.Effects.loadEffect string:blur`. Screenshots are measured with `examples/contrast` (agent-notes/testing.md "Evidence").
