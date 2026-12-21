# Testing
Read before running or writing tests: the nested harness, e2e scripts, live runs, evidence, fuzzing.

## Commands

The everyday four (build, fmt + clippy, test, deny) are in AGENTS.md "Build and test". Display numbers: AGENTS.md "Rules for every task".

```sh
nix develop -c scripts/e2e/all.sh overlay               # overlay e2e on cosmic/niri/kwin/sway/hyprland → docs/verification/phase1/overlay
nix develop -c scripts/e2e/all.sh area                  # area mode (picker, in place, copy), plus two-monitor sway → docs/verification/phase1/area
IWR_E2E_SOFTWARE=1 nix develop -c scripts/e2e/all.sh overlay <out>   # same with no GPU (CI mode)
IWR_E2E_OVERVIEW_ONLY=1 nix develop -c scripts/e2e/all.sh area        # rebuild summary.md/overview.png only
nix develop -c scripts/e2e/no-panic.sh 109 <out>         # Weston without layer-shell: error, not panic
TMPDIR=$PWD/.cache/tmp nix develop -c scripts/e2e/x11-overlay.sh 270 <out>   # the overlay on X11: Xvfb -noreset + Openbox + picom, fullscreen stimulus; knobs IWR_X11_OVERRIDE_REDIRECT=0|1, IWR_X11_E2E_NO_PICOM=1, IWR_X11_E2E_DPI=120 → docs/verification/phase2/x11 (docs/phase2/x11-overlay.md)
IWR_MODELS_DIR=… TMPDIR=$PWD/.cache/tmp nix develop -c scripts/e2e/x11-overlay.sh 270 <out> run [FRAMES_DIR]   # `iwannaread run` on X11 reading card frames (OPUS-MT): a translation reaches the X11 overlay
IWR_MODELS_DIR=… TMPDIR=$PWD/.cache/tmp nix develop -c scripts/e2e/x11-run.sh 272 <out>   # the whole app on X11: `iwannaread run --window` reads a fullscreen stimulus through X11 window capture, draws in the X11 overlay, the XGrabKey toggle-arrange hotkey via xdotool, pause/resume, in place, OCR never reads the overlay, then iwr-novel (IWR_X11_E2E_NO_NOVEL=1 skips it); IWR_X11_E2E_BIN=DIR runs another build
TMPDIR=$PWD/.cache/tmp nix develop .#gnome -c scripts/e2e/x11-gnome.sh 272 <out> foot   # the X11 overlay on headless GNOME (Mutter + XWayland) over a fullscreen Wayland game; `stimulus` for an X11 game; displays N and N+1 → docs/verification/phase2/x11
TMPDIR=$PWD/.cache/tmp nix develop -c scripts/e2e/x11-settings.sh 270 <out>   # the settings sheet on X11 (Openbox): keyboard on demand and back to the game, typing, Ctrl+V/C ($IWR_XCLIP), cursor shapes via XFixes (iwr-x11-probe `cursor`) → docs/verification/phase2/x11-settings/openbox
TMPDIR=$PWD/.cache/tmp nix develop .#gnome -c scripts/e2e/x11-settings-gnome.sh 272 <out> foot|stimulus   # the same on GNOME 50.4; IWR_X11_WORKAREA=0 places over the top bar so Mutter moves the windows (readback check) → docs/verification/phase2/x11-settings/gnome-*
TMPDIR=$PWD/.cache/tmp nix develop -c scripts/e2e/x11-monitors.sh 271 <out>   # two RandR monitors on one Xvfb ($IWR_XRANDR --setmonitor), scales 1 and 1.5: placement, following the game, ctl display copy, Xft.dpi winning → docs/verification/phase2/x11-settings/monitors
nix develop -c scripts/e2e/shell.sh 130 <out>            # tray (waybar), pause (also `ctl pause` in the tray), settings and per-game profiles across a restart
IWR_MODELS_DIR=… nix develop -c scripts/e2e/area-sync.sh 251 <out>   # `run` on sway: moved areas reach the pipeline, saved display, mirror picker cancel, target language → docs/verification/phase2/overlay-review
nix develop .#nightly -c scripts/fuzz.sh [secs]          # every cargo-fuzz target with ASan; crashes land in fuzz/regressions/
nix develop .#nightly -c scripts/asan.sh                 # unit tests under AddressSanitizer (std rebuilt)
nix develop .#nightly -c cargo miri test -p iwr-capture copy_buffer   # Miri on the unsafe PipeWire buffer copy
nix develop -c scripts/e2e/capture-all.sh                # iwr-capture: window/portal capture + geometry, displays 180-189 → docs/verification/phase1/capture
IWR_MODELS_DIR=… nix develop -c scripts/e2e/x11-capture.sh 280   # X11 capture on Xvfb + openbox (:280, :281), and the pipeline reading a line → docs/verification/phase2/x11-capture
nix develop -c scripts/e2e/pipeline.sh cosmic 201 <out> vn   # `iwannaread run` L3: VN lines → translations, latency budget (also kde; area; guard)
IWR_LLAMA_URL=… IWR_ENV_FILE=… nix develop -c scripts/e2e/pipeline-all.sh   # every pipeline run, displays 201-209 → docs/verification/phase1/pipeline
IWR_LIVE=1 nix develop -c scripts/e2e/pipeline-live.sh <out> vn|area   # on the LIVE desktop, only with the user's go-ahead (see "Live runs")
for t in x86_64-pc-windows-msvc aarch64-apple-darwin; do nix develop -c cargo check --target $t -p iwr-ui -p iwr-surface -p iced_layershell; done   # the app itself now builds OCR (C code) everywhere: check it with the gnu target, the PC or the Mac
nix develop .#windows -c cargo test --target x86_64-pc-windows-gnu -p iwr-core   # Windows tests under Wine (headless; DISPLAY cleared)
IWR_WIN_HOST=… nix develop -c scripts/windows/overlay-e2e.sh [out]   # `iwannaread overlay` on the Windows PC's desktop (guarded, under the PC's lock; W32E_SKIP_BUILD=1 reruns the staged build): render, CJK, in place, click-through, focus, topmost, Arrange drag, peek, monitors, capture exclusion → docs/verification/phase3/win32-backend
IWR_MAC_HOST=… scripts/mac/sync.sh run build --release -p iwannaread && IWR_MAC_HOST=… scripts/mac/overlay-e2e.sh <name>   # `iwannaread overlay` on an unlocked Mac, inside the S6 runner app (its grants; never rebuild it: ad-hoc signed): 62 checks and screenshots in .cache/mac/overlay-e2e/<name> (docs/phase4/appkit-backend.md)
IWR_MAC_HOST=… scripts/mac/sync.sh run build --release -p iwannaread -p iwr-minigames -p iwr-bus --bins --examples && IWR_MAC_HOST=… scripts/mac/run-e2e.sh <name> [main,finder,fresh]   # `iwannaread run` on an unlocked Mac over iwr-novel: the app, a bundle started as Finder does (no grants), a first start with Local AI
nix develop -c spikes/hooked-wine/scripts/run.sh x86|x64|x64-builtin   # real Textractor under Wine → TextractorSource, displays 221–223 → docs/verification/phase1/hooked-wine
scripts/vm/kde/run.sh ssh "IWR_CHROMIUM=… bash /repo/scripts/vm/kde/console.sh /tmp/console-vn vn"   # a console end to end in the KDE VM (also rhythm) → docs/verification/phase2/console
nix develop -c scripts/vm/fedora/first-start.sh .cache/vm/fedora/out/final   # a first start on Fedora 44 KDE with the Flatpak (scripts/vm/fedora/run.sh) → docs/verification/phase2/fedora
set -a; . ./.env; set +a; nix develop -c cargo test -p iwr-translate --test live_screen_text -- --ignored --nocapture   # live: real game screen text through Claude, no commentary
ICED_TEST_BACKEND=wgpu IWR_SNAPSHOT_DIR=$PWD/target/ui-snapshots nix develop -c cargo test -p iwr-ui --test snapshots   # headless panel render (also tiny-skia)
ICED_TEST_BACKEND=tiny-skia nix develop -c cargo test -p iwr-ui --test snapshots   # pixel-exact golden check (crates/ui/tests/golden), same on every OS
ICED_TEST_BACKEND=tiny-skia nix develop -c cargo test -p iwannaread sheet_in_every_theme   # the settings sheet in every theme (crates/app/tests/golden)
nix develop -c scripts/e2e/phone-view.sh                 # iwr-remote's page in headless Chromium (DevTools protocol), 127.0.0.1 only → docs/verification/phase2/phone-view
nix develop -c scripts/e2e/mirror.sh 131 <out> [FRAMES_DIR]   # the release app on a folder of frames as its card (`--capture card:frames:DIR`): mirror never blank, old text gone with its line, sizes
nix build .#iwannaread && nix run .#iwannaread -- run --translator opus-mt   # the Nix package (docs/phase2/packaging.md); nixosModules.default; nix build .#checks.x86_64-linux.nixos-module
nix develop .#flatpak -c scripts/packaging/flatpak.sh deps|build|bundle|install|lint   # the Flatpak, in scratch installations under .cache/packaging
nix develop -c scripts/e2e/packaging.sh flatpak-kde|flatpak-sway|flatpak-cosmic-raw|nix-cosmic|nix-cosmic-default-engine|appimage-cosmic <display> docs/verification/phase2/packaging   # packaged builds end to end, displays 240–245 (all: scripts/e2e/packaging-all.sh)
IWR_REQUIRE_MODELS=1 IWR_SNAPSHOT_DIR=$PWD/.cache/snap nix develop -c cargo test -p iwr-minigames   # the mini games: logic, plus headless render + OCR of every screen against the truth ("Mini games")
nix develop -c cargo test -p iwr-bus --test x11_hotkeys   # X11 hotkeys (XGrabKey) on a nested Xvfb, keys through XTEST; display $IWR_X11_TEST_DISPLAY (default :286, never number 0), a free number for "no server"
nix develop -c scripts/e2e/x11-hotkeys.sh 286 docs/verification/phase2/x11-hotkeys   # the same provider driven with xdotool, holder and second client → xdotool-run.txt
nix develop -c scripts/e2e/minigames.sh all docs/verification/phase2/minigames   # `run` reading the mini games on sway (subtitle and area), scored by CER, displays 256–258
TMPDIR=$PWD/.cache/tmp nix develop -c scripts/e2e/overlay-polish.sh all docs/verification/phase2/overlay-polish   # auto-contrast measured in screenshots (examples/contrast), history wheel (`iwr-wl-input scroll N`), `ctl peek`, displays 305–307
TMPDIR=$PWD/.cache/tmp nix develop -c scripts/e2e/sheet-overlap.sh <sway|kwin> 328 <out> [1280x800|1920x1080]   # the bar never overlaps the open Settings sheet: geometry, pixel probe, bar restored on close; IWR_SWAY_OUTPUTS=2 adds the `reorder` case; IWR_APP_BIN=<older build> for a before run; displays 328–331 → docs/verification/phase2/sheet-overlap (docs/phase2/sheet-overlap.md)
nix develop -c scripts/eval/ocr-set.sh && IWR_REQUIRE_MODELS=1 IWR_REQUIRE_OCR_SET=1 nix develop -c cargo test --release -p iwr-vision --test cer_gates -- --nocapture   # CER gates per bucket (eval/ocr/cer-gates.json); the real-game bucket when .cache/screens/real-game exists (docs/phase2/quality.md)
nix develop -c scripts/eval/mt-replay.sh [OUT]           # MT cassettes replayed through the session + chrF floors (eval/mt/gates.json); no network
scripts/eval/rerecord-cassettes.sh openrouter|llama URL  # maintainer only: live re-record (key from env or .env), then new floors
nix develop -c scripts/e2e/latency.sh 310 <out> [part] [scripts/e2e/latency-budget.json]   # p50/p95 per span (IWR_SPAN_LOG) on the novel, app on CPUs 0-3, loadavg recorded; never two at once
nix develop -c cargo bench -p iwr-capture -p iwr-vision -p iwr-pipeline --bench frame --bench hot --bench layout -- --noplot   # criterion microbenchmarks
scripts/canary/models.sh [--full] models.toml scripts/canary/dev-models.tsv   # model-hash canary: HEAD + size + LFS sha256 (--full downloads)
scripts/power/rapl.sh idle 60 | app-idle OUT 310 60 | lines OUT 310   # maintainer, with sudo: RAPL power (energy_uj is root-only here)
nix develop -c scripts/qa/matrix.sh [OUT] [KIND…]        # release QA: packaging.sh <nix|flatpak>-<cosmic|kde|sway|niri|hyprland>[-raw] per desktop, displays 300-304; also scripts/qa/{gnome,x11,update,models,i18n,uninstall}.sh (docs/phase2/release-qa.md)
```

## CI

What runs when, the classifier's rules and the minute estimates: [`docs/phase2/ci.md`](../docs/phase2/ci.md). The commands and facts:

- **`ci.yml`** classifies the change first (`scripts/ci/changes.sh`: changed paths in, `key=value` out), then runs only the jobs it needs; the merge queue, a push to `main` (unless the queue already checked that tree: `scripts/ci/tree-verified.sh`) and a run by hand run everything. `ci` is the one required check (`scripts/ci/gate.sh`). `nightly.yml` runs only when main moved since the last green scheduled run (`scripts/ci/since-last-run.sh`).
- **Test the CI scripts** (bash and jq, a second): `scripts/ci/changes_test.sh --live`, `gate_test.sh`, `since_last_run_test.sh`, `tree_verified_test.sh`. `--live` also checks that every tracked file has a rule in `changes.sh` (an unlisted file runs everything on every pull request that touches it: add a rule). Lint them with `nix shell nixpkgs#actionlint nixpkgs#shellcheck -c bash -c 'actionlint .github/workflows/*.yml; shellcheck -x scripts/ci/*.sh'`.
- **What a pull request would run**: `git diff --no-renames --name-only origin/main...HEAD | scripts/ci/changes.sh` (reasons per path on stderr).
- **A new crate or a new data file a test reads** (`include_str!("../../…")`, `CARGO_MANIFEST_DIR/../..`): a crate under `crates/` or `tools/` is picked up from `cargo metadata`; a file outside every crate needs a `pkg:<crate>` line in the rules table of `changes.sh`, or its change will not run that crate's tests on a pull request.
- **Local stand-ins for every job** (no runner needed): the `linux` job is `nix develop -c cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `ICED_TEST_BACKEND=tiny-skia cargo test --workspace`, `cargo deny check`, `cargo run -p iwr-models -- check-licences`, `scripts/notices.sh --check`, then the Wine and cross-check steps of ci.yml; `quality` is the steps of the same name (`scripts/eval/*`, `cargo test --release …`); the two native jobs run on the Mac and the Windows PC with `scripts/mac/cargo.sh` and `scripts/windows/cargo.ps1`.
- **ONNX Runtime on the native runners**: `ort-sys` downloads nothing, so `scripts/ci/ort.sh <win-x64|osx-arm64>` fetches Microsoft's NuGet package (sha256 checked) and prints `ORT_LIB_LOCATION` and the rest; without it the first CI run could not link `iwr-vision`'s tests on either runner.
- **Caches**: `Swatinem/rust-cache` per job (`linux`, `quality`, `l0`, `native-<os>`), saved only by push and manual runs, restored by pull requests; keyed on `flake.lock` because the toolchain comes from Nix and the action cannot see it. The Nix store is not cached: the dev shell (5.7 GB) comes from cache.nixos.org in about 70 s, and the old binary-cache action was rate limited and failed to authenticate on every run.
- **Disk**: a bare runner has about 14 GB free; the nightly e2e job once ran out (83 MB left). `scripts/ci/free-disk.sh` deletes unused preinstalled toolchains in the background, and CI builds with `CARGO_PROFILE_DEV_DEBUG=line-tables-only`.
- **Line endings**: `.gitattributes` checks text out with LF on every OS (GitHub's Windows runners set `core.autocrlf=true`, which turned the prompt goldens into CRLF and failed the byte-for-byte tests) and never converts `tests/fixtures/`, `tests/data/`, `fuzz/seeds/`, `docs/verification/` or `THIRD-PARTY-NOTICES`. A new byte-exact file elsewhere (CRLF on purpose, an odd binary) needs a `-text` line there. Check what a Windows checkout gets: clone with `-c core.autocrlf=true` and count `\r` in the file.
- **GitHub only**: the repository is public, so GitHub-hosted runners cost nothing; a schedule runs the workflow files on the default branch, `main`.

## Evidence

The rule (AGENTS.md "Correctness bar: verify everything, keep the evidence"): every visual or behavioural claim needs committed evidence under `docs/verification/<phase>/<topic>/` (screenshots `NN-short-description.png`, logs or measurement data next to them as `.txt`, `.json`, `.csv`), a report in `docs/spikes/` that says what each image proves, the exact commands used, and your own look at every screenshot.
- Prefix each spike's evidence files with the spike's name, so a cleanup glob never deletes another spike's files.
- To label images, ImageMagick needs an explicit font: `-font "$(fc-match -f '%{file}' 'DejaVu Sans')"`.
- **Evidence size:** `scripts/e2e/all.sh` shrinks its PNGs with `oxipng` (lossless, about 30%). Do the same for any evidence folder before committing.
- **Never `oxipng` a golden** (`*/tests/golden/`). `iced_test`'s `matches_image` compares the PNG's raw decoded frame with RGBA bytes, so a re-encode to RGB or a palette fails every comparison.
- Park the pointer before pixel probes: cursors appear in screenshots, and nested KWin draws a huge one at 0,0.
- **Measuring text contrast in a screenshot** (`target/debug/examples/contrast`, `tools/minigames/examples/contrast.rs`): ink is the pixels near the reported text colour grown over connected pixels under 3:1 against it (thin stems at fractional positions are drawn grey: a "[" stem was 171/211 grey and, counted as background, gave 2.65 for an 18:1 block); everything within 4 px of ink (anti-aliasing, outline) is left out; the rest is the background, judged at its 1st percentile. It fails with too little ink, too little background, or a flood over 4× the ink (text on a background as light as itself). Measure right after the overlay's `blocks` event: a later shot can catch the game's next line with no block over it.
- Pixel probes guard the case where a suite passes while a compositor shows the game as solid black (Phase 0: 16/16 passed that way; only looking caught it).

## Parallel jobs

Each parallel job gets its own X display number, state dir and short runtime dir (`$IWR_RT_BASE/iwr-rt<N>`, the base defaulting to `/tmp/iwr-<uid>`: socket paths max 108 bytes; `scripts/rt.sh` defines it, so every script and the Rust guards agree), so jobs never share a compositor, a socket or a `Cargo.lock`. Pick an unused range, and add it here in the same change. Taken: 77 (setup-resume e2e), 100–106 (overlay e2e), 109 (no-panic), 110 (GNOME, plus 111), 111–115, 140–145 and 150–159 (ad-hoc), 120–126 (area e2e), 127 (card-trouble), 128 (compositor-restart), 129 (close), 130 (shell), 131 (mirror), 160–199 (Phase 1 crate agents; 180–189 capture), 200–219 (pipeline), 220–223 (hooked-wine), 230–235 (S6 Win32), 240–249 (packaging, with runtime dirs iwr-rt247–249), 251 (area-sync), 254–255 (geometry), 256–259 (mini games), 260–264 (geometry live), 265–267 (capture cost), 270–275 (X11 overlay), 280–285 (X11 capture), 286–287 (X11 hotkeys), 300–304 (setup and presets), 305–309 (overlay polish), 312–315 (packaging), 310–311 (quality), 328–331 (sheet overlap), 316–319 (local AI e2e), 320–323 (local AI picks), 324–327 (local AI CPU), 332–335 (app id), 336–339 (media), 340–343 (film), 344–347 (docs 2)
.

## Test in nested sessions, not on the live desktop

Your desktop session may be shared with other people and agents. Test in the nested harness. Do not open windows, overlays or fullscreen surfaces on the live session, take whole-desktop screenshots of it, or connect test clients to it, unless the user has said so for that run. Ask again before each run, because a run takes over the active monitor and the keyboard focus.

- **Your shell environment points at the live session** (`WAYLAND_DISPLAY=wayland-1`, `DISPLAY=:0`, `XDG_SESSION_ID`, `/run/user/1000/bus`). Always `source <state>/env` from the harness before running a client. Never write `start && source env && client &`: the `&` backgrounds the whole chain, so `source` never applies and the client connects to the live session. Test clients should refuse to run unless `XDG_RUNTIME_DIR` is an `iwr-rt*` dir.
- **Isolate the buses.** Every session gets a private session bus (`scripts/nested/dbus-session.conf`, a minimal config; NixOS's `session.conf` makes a private daemon never answer `Hello`) and no system bus (`DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent/...`). Without this, a nested KWin followed the real logind session, ran its screen locker, and may have set the real session's `LockedHint`. Never run `loginctl` lock or unlock, and never call logind.
- **PipeWire and WirePlumber in a test session** must disable `monitor.alsa`, `monitor.alsa-midi`, `monitor.v4l2`, `monitor.libcamera`, `monitor.bluez` and `monitor.bluez-midi`. Otherwise they open the host's real audio cards, camera and Bluetooth.
- **Nested Hyprland** tries to open the real `/dev/dri/card*` and `/dev/input/*`. Only run it via `scripts/nested/session.sh start hyprland …`, which wraps it in `bwrap --dev-bind / / --tmpfs /dev/input --tmpfs /dev/dri --dev-bind /dev/dri/renderD128 /dev/dri/renderD128`. Its process name is `.Hyprland-wrapp`; a crashed one ignores SIGTERM and needs `kill -9`.
- **Never let a nested XWayland take `:0`**, the live display. `/tmp/.X0-lock`, holding PID 1, reserves it inside the sandbox's private `/tmp`.
- `pgrep -f` / `pkill -f` match your own shell, whose command line contains the pattern, and kill it. Use `pgrep -x <name>`, a `[b]racket` pattern, or saved PIDs.
- **Keep logs out of the host journal.** cosmic-comp and xdg-desktop-portal-cosmic always log to journald, so run them under `bwrap --dev-bind / / --tmpfs /run/systemd/journal --` (session.sh does this for cosmic-comp). Qt programs need `QT_FORCE_STDERR_LOGGING=1` and PipeWire needs `PIPEWIRE_LOG_SYSTEMD=false`; session.sh exports both. Test runs once wrote about 5,000 lines into the user's journal. Check with `journalctl --user -o verbose | grep _EXE=`.
- Unset `XDG_SESSION_ID XDG_SEAT XDG_VTNR` in every test environment; the harness env files do.
- **A live COSMIC session**, only when a task explicitly needs it: `cosmic-screenshot --interactive=false --notify=false --modal=false -s DIR` captures every monitor, so crop and never commit unrelated content.

## Live runs

`IWR_LIVE=1 scripts/e2e/pipeline-live.sh <out> vn|area` runs on the live desktop: only with the user's go-ahead for that run (ask again each time).
- The live cosmic-comp offers `zwp_virtual_keyboard_v1` but no virtual pointer. `iwr-wl-input` falls back to keyboard only, so lines advance with Enter.
- COSMIC does not focus a window started without an activation token while another app has focus. `tools/cosmic-activate` (`iwr-cosmic-activate "<title>"`) activates it through `zcosmic_toplevel_manager_v1`, as the dock does. The toplevel list can lag a new window, so retry.
- Keys go out only while the game reports keyboard focus (`iwr-stimulus` logs `focus` events). A lost focus stops all typing, so a key can never land in the user's own windows.
- A person at the desk spoils a run: their clicks reach the overlay and the game. Ask them to step away until it ends, and close the game before scoring, so later clicks cannot add lines.
- The live session's settings, translation memory and control socket are private to the run (`XDG_CONFIG_HOME`, `IWR_CONTROL_SOCKET`), and hotkeys and the tray are off.
- The same script runs in the KDE VM: agent-notes/machines.md "KDE Plasma VM".

## Test harness

`scripts/nested/session.sh start <cosmic|niri|kwin|sway|weston> <display> <state-dir>` starts an isolated compositor, and `scripts/nested/shot.sh <state-dir> out.png` screenshots it. It verifies the compositor answers a real `wayland-info` round-trip before returning, refuses a display that's already in use, and cleans up if startup fails.

```sh
scripts/nested/session.sh start cosmic 120 .cache/sessions/cosmic
source .cache/sessions/cosmic/env        # WAYLAND_DISPLAY, XDG_RUNTIME_DIR, IWR_XVFB_DISPLAY, private buses
foot &
scripts/nested/shot.sh .cache/sessions/cosmic out.png
scripts/nested/session.sh stop .cache/sessions/cosmic
```

| Compositor | How it runs | Input injection | Client rendering |
|---|---|---|---|
| cosmic (cosmic-comp 1.9.0, upstream nixpkgs build) | nested on Xvfb, winit backend, 1280x800 at 0,0 | `DISPLAY=$IWR_XVFB_DISPLAY xdotool …` (there is no `--display` flag) | GPU |
| niri 26.04 | nested on Xvfb | xdotool | software GL (`WGPU_BACKEND=gl LIBGL_ALWAYS_SOFTWARE=1`): nested niri on llvmpipe can't import GPU dmabufs and stops responding |
| kwin 6.7.5 | nested on Xvfb, `--no-lockscreen`, Autolock off | `target/debug/iwr-wl-input` via `org_kde_kwin_fake_input`. KWin ignores forwarded X input, and grants fake input only to executables with a `.desktop` file, which session.sh registers via `kbuildsycoca6` | GPU |
| sway 1.12 | headless, gles2 on the render node (pixman without one) | `iwr-wl-input`: one persistent virtual pointer and keyboard. Headless sway has no input devices, so `swaymsg seat … cursor` silently does nothing, and `wtype` loses the first key | GPU |
| hyprland 0.56.2 | nested in a headless labwc 0.20.2 on the render node, which is the only host offering `xdg_wm_base` v6 and dmabuf v4. Its output is enabled only after the host configures it, or wlroots kills it. Lua config: `.conf` puts a deprecation banner on screenshots | `iwr-wl-input` connected to Hyprland | GPU only |
| weston 16 | headless, no layer-shell | — | — (negative tests) |

Headless GNOME has its own session script: agent-notes/capture.md "Headless GNOME".

## Machines without NixOS or without a GPU

GitHub's Ubuntu runners are both. `scripts/nested/session.sh` supplies what is missing (`scripts/nested/host-env.sh`) and puts it in the session's `env` file for the clients; on NixOS it adds nothing.

- **GL drivers.** nixpkgs' libglvnd and Mesa look for drivers only in `/run/opengl-driver`, which only NixOS makes. Without it cosmic-comp and niri exit with `Egl(DisplayNotSupported)`, and wgpu finds no adapter, so iced falls back to tiny-skia and the overlay paints the game black (every input check still passes; only the pixel probes see it). The harness points `__EGL_VENDOR_LIBRARY_FILENAMES`, `LIBGL_DRIVERS_PATH`, `GBM_BACKENDS_PATH`, `VK_DRIVER_FILES` and `LD_LIBRARY_PATH` at the Mesa of `flake.lock`. A script that starts a GL program without session.sh (the X11 ones, `scripts/x11/session.sh`) doesn't get this yet.
- **Compositor versions.** Off NixOS `nixpkgs#…` is whatever nixpkgs-unstable is that day, so the harness takes the compositors from `flake.lock` there. KWin 6.8 refuses the nested X11 backend without DRI3 1.2 (`X11 server is missing support for DRI3 1.2+`), which Xvfb lacks: before moving the lock past KWin 6.7, the KWin session needs another backend (`--virtual` is the candidate, not tried).
- **Fonts.** A bare Ubuntu has no Japanese font, so the fake game drew boxes. The harness writes a `fonts.conf` with the dev shell's Noto Sans CJK and DejaVu.
- **User namespaces.** Ubuntu 24.04's AppArmor rule refuses them to bwrap and to Chromium's sandbox (`phone-shot.sh`). `sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0` allows them (the nightly does); without it cosmic-comp runs without bwrap and logs to the journal, and the phone view check fails.
- **Speed.** `IWR_E2E_SOFTWARE=1` runs half as many sessions at once as there are cores. With five on 4 cores the overlay's own 6 s Arrange timeout ended between a screenshot and the next click.
- **Nothing to skip:** cosmic, niri, KWin and sway pass every overlay and area check on llvmpipe. Only Hyprland needs a render node.
- **When a session does not start**, the end of its compositor log is in the caller's output, and the nightly uploads every session's logs (`session-logs/` in the `e2e` artifact).
- **Reproduce a runner locally** with bubblewrap: unpack `ubuntu-base-24.04.*-base-amd64.tar.gz` (cdimage.ubuntu.com, check its SHA256SUMS), then `bwrap --bind <rootfs> / --ro-bind /nix/store /nix/store --ro-bind /nix/var/nix /nix/var/nix --proc /proc --dev /dev --tmpfs /tmp --tmpfs /run --bind <checkout> <checkout> --unshare-pid --die-with-parent --clearenv …` with `NIX_REMOTE=daemon`, a CA bundle, `/etc/resolv.conf`, and nix and git on `PATH`. `--dev /dev` has no `/dev/dri` and `--tmpfs /run` no `/run/opengl-driver`. Add `taskset -c 0-3` for the runner's four cores, and `--unshare-user --disable-userns` for the AppArmor rule. From a worktree, also bind the main checkout's `.git`.

## Harness facts

- **Xvfb runs with `-noreset`.** By default it restarts when its last client leaves, and a compositor that connects at that moment is refused: cosmic-comp opens the display twice and failed 3 of 10 starts with `XOpenDisplayFailed` (0 of 10 with `-noreset`).
- **`wayland-info` exits 0 on a connection that just closes**, so session.sh looks for `wl_compositor` in its output before it calls a compositor ready.

- Give each parallel job its own display number and state dir; the taken numbers are in AGENTS.md "Rules for every task".
- `IWR_SWAY_OUTPUTS=2` gives headless sway a second monitor: HEADLESS-2, 1920x1080, at 1280,0. Then give `iwr-wl-input` the whole layout as its extent (3200 1080). Run `swaymsg focus output HEADLESS-1` before starting the game, because sway focuses the newest output.
- The e2e scripts share `scripts/e2e/lib.sh`: `e2e_start`, input helpers (`click`, `rclick`, `drag`, `type_keys`), `shot`, `status`, `luma`, `near`, `check` and `e2e_finish`. `ctl status` reports where the Arrange toolbar and the picker's action bar are, so e2e scripts click the real buttons.
- **jq 1.8 keeps number literals.** `1007.0` from serde prints as `1007.0`, so string-compare only after `map(round)`, and strip the fraction before bash arithmetic (`${game_h%.*}`): `$((800.0 - 1))` is an error that skips its `check` line without recording a failure.
- `iwr-stimulus --scene rhythm` is a fullscreen rhythm-game screen with six text blocks. It logs their rects (window logical coordinates) as a `blocks` event on every resize, so tests can feed the overlay exactly where the text is.
- Xvfb listens only on an abstract socket here; probe it with `xwininfo -display :N -root`.
- Runtime dirs are `$IWR_RT_BASE/iwr-rt<N>` (default `/tmp/iwr-<uid>`, made 0700; `scripts/rt.sh`) and must be short: Unix socket paths are limited to 108 bytes. A guard refuses to run unless `XDG_RUNTIME_DIR` matches `*/iwr-rt*`, never a fixed path, so the live `/run/user/<uid>` is refused on any machine. A new script that makes a runtime dir sources `scripts/rt.sh` and calls `iwr_rt_dir <N>`.
- **Never use `ICED_BACKEND=tiny-skia` for the overlay.** softbuffer presents without alpha, so the transparent overlay paints the game black.
- After an input-region change, a compositor sends `wl_pointer.enter` only on the next motion. Nudge the pointer before clicking (`scripts/e2e/overlay.sh` does).
- Park the pointer before pixel probes: cursors appear in screenshots, and nested KWin draws a huge one at 0,0.
- XWayland in the nested sessions: `/tmp/.X11-unix` is read-only in this sandbox, so use `spikes/geometry/scripts/session-xw.sh`, which bind-mounts a tmpfs there. Clients reach that XWayland only through the abstract socket, so use libxcb (`x11rb::xcb_ffi`). sway starts XWayland lazily: hold an X connection open first.
- `spikes/geometry/scripts/session-xw.sh` adds `--xwayland` to a copy of session.sh's KWin command line with sed. Keep the pattern in sync: adding `--no-lockscreen` broke it once.
- Tests that start `iwannaread run` with a fresh config need `IWR_NO_SETUP=1`, and `IWR_NO_HOTKEYS=1` skips the 5 s portal timeout on private buses (agent-notes/app.md "First-run setup", "App shell").
- **Arrange ends by itself after 6 s without input** (`ARRANGE_IDLE`, `crates/app/src/overlay.rs`; `arrange_idle_exit` in the overlay log). A test that enters Arrange, then takes a screenshot or a probe before it drags, can land in Reading at high load: the Openbox X11 drag failed 2/2 at load ~140 with a 7.2 s gap, and passed 8/8 at ~70 with 3.5-5.4 s (`docs/verification/phase2/x11/drag-ab/`). Re-check `ctl status` `.mode` right before acting, and wait for the result (poll the panel), never a fixed sleep.

## Input

- `iwr-wl-input` also takes `key CODE`, `combo ctrl+alt+y` and `rclick`.
- Sway doesn't route a virtual keyboard into waybar's GTK menus, so drive them with the pointer. `scripts/e2e/shell.sh` tests the tray in waybar on headless sway.

## Leftovers and stray processes

- `scripts/e2e/leftovers.sh $IWR_RT_BASE/iwr-rt<N>` lists processes left in a session. `pgrep -x` matches only the first 15 characters of a name.
- Headless Chromium can outlive its driver (`ppid=2`) and keep deleted profile files open. Find it with `pgrep -f iwr-phone-view` and kill it by PID.

## `/tmp` fills up

`/tmp` is a 13 GB tmpfs, shared with other projects' sessions; most of its use is invisible from here. When the Bash tool reports ENOSPC:
- write command output to a file under `.cache/` and read that file;
- run e2e scripts with `TMPDIR=$PWD/.cache/tmp`.

## Keyring tests

Keyring tests run only inside `scripts/secrets/isolated-keyring.sh` (private bus, scratch gnome-keyring under bwrap); never call `SecretStore::platform()` elsewhere in tests. The one exception is `crates/store/tests/keyring_windows.rs`: Windows only and `#[ignore]`d, it saves, reads and deletes a throwaway entry in the real Credential Manager. Build it with `scripts/windows/sync.sh test -p iwr-store --test keyring_windows --no-run`, then run its exe with `--ignored` in the desktop session (`windows-session.ps1`): an SSH key login has no credential vault (`ERROR_NO_SUCH_LOGON_SESSION`). Only the Secret Service store accepts a `label`; the Windows and macOS stores refuse unknown modifiers (`secrets.rs` `label_modifier`). ksni reads only `DBUS_SESSION_BUS_ADDRESS`, so a test that sets it must be alone in its binary.

## Fuzzing, ASan and Miri

`nix develop .#nightly` has the latest nightly Rust that ships Miri, plus cargo-fuzz (L0: `scripts/fuzz.sh`, `scripts/asan.sh`, `cargo miri test`; commands in "Commands"). Crashes land in `fuzz/regressions/`. Its target dirs (`target/asan`, `target/miri`, `fuzz/target`) are large: delete them when done.

## Mini games

`tools/minigames` (package `iwr-minigames`) builds two original games that run on Linux, Windows and macOS (plain `iced::application` on winit) as test targets: `iwr-novel` (a short visual novel: title card, name plate, typewriter, furigana, a three-way choice, backlog, a pause menu that dims the scene, English quick-menu labels) and `iwr-rhythm` (song select, four lanes, the lyric and the next one changing on the beat, judgement words, スコア/コンボ counters, results). Controls, every flag and the log format are in the crate docs (`tools/minigames/src/lib.rs`); the report is `docs/phase2/minigames.md`.
- **Know what is on screen:** `--log FILE` writes `text_shown` / `text_complete` / `text_hidden` with each text's rect (window-logical px), speaker and reference English (`en`) on the shared clock (`mono_ns`), plus `screen`, `input`, `choice`, `judgement`, `results`. `--truth FILE` writes every text with its English and exits. A typewriter line is `text_shown` with `complete: false` when it starts and `text_complete` when the last character is out: the moment iwannaread should translate it, once.
- **Unattended runs:** `--autoplay` plays with no input; its choices, charts and judgements depend only on `--seed` (not on frame timing). `--hold MS` holds autoplay on the first screen so a reader started after the game sees it from the start; `--speed X` runs game time faster; `--quit-at-end` exits at the end card or after the last song; `--tour` (novel) also opens the backlog and the menu once each.
- **Where the text is:** rects are fractions of the window (`novel::layout`, `rhythm::layout`) and come with every `text_shown`. The novel's box and name plate sit inside the bottom 38 % that `run`'s default dialogue region reads (`iwr_pipeline::DIALOGUE_FRACTION`); its English quick-menu labels (Auto, Skip, Log, Save, Load, Menu) are inside it too, on purpose.
- **Scoring:** `target/debug/examples/score <subtitle|area> --game G --pipeline P [--status S] [--origin X,Y] [--kinds K]` scores a run: lines read (CER ≤ 0.05 or one character), partial reads (a typewriter prefix), translations per line, and whether drawn blocks land on the game's text (`scripts/e2e/minigames.sh` runs it).
- **`no_partial_reads` was load-sensitive:** at load 40+ the debug game's late frames stretched a typewriter gap past the gate's clock-only settle (docs/phase2/overlay-polish.md "Session 4"). The gate now settles on frame times and treats a stall as no quiet (agent-notes/pipeline.md "The change gate's settle"). To compare branches under load, alternate base and branch, 6 or more each: `IWR_E2E_PROFILE=<dir relative to target/>` picks other binaries, `IWR_E2E_WRAP="taskset -c 0-3"` pins the game and the app, `IWR_E2E_APP_ARGS="--stall-grace 0"` passes `run` flags.
- **Fonts:** `--font FILE` (repeatable, `--font-family NAME`), else `$IWR_FONT_REGULAR`/`$IWR_FONT_BOLD`, else a Japanese system family (Windows: Yu Gothic, Meiryo, MS Gothic; macOS: Hiragino Sans). Without a named Japanese family cosmic-text draws kanji with the locale's Han fallback (en-US: Microsoft YaHei, PingFang SC), which are Chinese glyph shapes.
- In sway a floating 1120x700 window gets a 1116x673 content area (title bar and border): take the game's size from its `resized` event, never from the flag.
- **On the Windows PC:** `scripts/windows/sync.sh run build -p iwr-minigames --bins`, then run `tools/minigames/scripts/windows-desktop.ps1` on the desktop through `spikes/win32-overlay/scripts/windows-session.ps1` (agent-notes/machines.md "Windows test machine"): autoplay only, no injected input, captures only where the game's window covers the area (`IWR_PROBE_OURS`).
