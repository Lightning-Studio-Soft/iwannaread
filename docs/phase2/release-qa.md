# Linux release QA for 0.1.0

ROADMAP Phase 2 "Quality": the device lab and the Linux release QA gates, run on
the release candidate (phase-2 at 3e77bf29 plus this branch's fixes) on
2026-12-04. Evidence: [`docs/verification/phase2/release-qa/`](../verification/phase2/release-qa/), one folder per
desktop (`matrix-summary.txt` lists every run).

## Go/no-go

**Go for 0.1.0 on Linux, with the Flatpak fix on this branch and the
limits below.** No release blocker is open.

- **Blocker found and fixed:** the Flatpak did not build at the release
  candidate. `packaging/flatpak/cargo-sources.json` predated the criterion
  benches (0b017536) and the vendored `ort-sys` (960bbd9d), and flatpak-builder
  builds offline: `no matching package named criterion found`
  ([log](../verification/phase2/release-qa/install/flatpak-build-1-criterion-missing.txt)).
  The Flathub submission would have failed the same way. Regenerated (only the
  criterion crates added and crates.io's `ort-sys` dropped), and a new check,
  `scripts/packaging/flatpak-sources-check.sh`, now runs in CI's `notices` job:
  it fails on the old file and passes on the new one.
- **Passed** (each a row below): the native build on COSMIC, KDE (nested
  KWin), sway, Hyprland, GNOME 50 and an Xorg session; the Flatpak on KDE and,
  with the documented override, on COSMIC, sway and Hyprland; the Flatpak's
  clear exit (status 3, a message) everywhere it cannot draw; **the user's first
  start on Fedora 44 KDE (Plasma 6.8.4), 38/38** (44/44 with the Local AI checks, 2026-12-05); the `.deb` and AppImage on
  Ubuntu 24.04 and the AUR package on Arch (install, three lines translated,
  remove); model download resume and SHA-256, and the download under an HTTP
  429; update from a 2026-10-09 build; i18n; uninstall; latency p95 within
  budget; every package carries a pinned `llama-server` for Local AI (see "Local AI in the packages").
- **Failed, not blocking:**
  - On X11, `pause` then an immediate line change: the old translation was
    removed while paused (1 of 27 checks; `blocks_gone` 46 ms after the
    pipeline logged `paused`). Pausing reaches the capture loop a frame late.
    Reading did stay paused, and the rerun passed 27/27 (see "Xorg").
  - niri: the overlay works, but nested niri cannot stream, so nothing was
    captured (the app showed the portal error in the overlay, as it should).
- **Not run, and why:**
  - the KDE Plasma VM (in use by lane iwr-blur); the Fedora 44 KDE VM covers
    KDE's real session, portal and login manager, and nested KWin 6.7.5 covers
    the window-capture path;
  - (done 2026-12-05: the Fedora run was repeated with the Flatpak rebuilt at
    8e526e42 (the ink-extent fix: in-place blocks keep to their line), which
    includes the compositor-blur change a2fb9183: 38/38,
    [bundle](../verification/phase2/release-qa/fedora/bundle.txt). Rebuild and
    rerun `first-start.sh` again if overlay code changes before tagging.)
  - the AppImage on a clean Arch: it needs the host's `libpipewire-0.3.so.0`,
    which `pacman -R` took away with the AUR package, so that run stopped at
    `error while loading shared libraries`
    ([status](../verification/phase2/release-qa/aur/arch-appimage-status.json)).
    This is the documented host requirement (README "Platforms"), not a new
    fault; it passed on Arch with `libpipewire` installed in the earlier run
    ([packaging](packaging.md) "Native packages"). Its screenshots in `aur/arch-appimage-guest/`
    show the game with no overlay, as that failure should;
  - (run 2026-12-05: Online AI in every target language failed, was fixed, and passes: see "Live AI in every target language" below.)

**Known limits a user meets** (README "Platforms", updated here):

- The Flatpak shows the overlay only on KDE Plasma. On COSMIC, sway, Hyprland
  and niri it needs the documented raw-socket override. On GNOME and X11
  sessions it cannot show the overlay at all (no layer-shell, no X11 socket in
  the sandbox): it exits with status 3 and says so. README now says to use the
  other packages there.
- niri: game capture goes through the portal, never verified end to end
  (nested niri cannot stream).
- GNOME: the overlay is an X11 window through XWayland; the game is picked in
  GNOME's own Share dialog.
- The built-in engine (OPUS-MT) translates Japanese to English only; other
  target languages need an AI engine. With another language chosen, Settings
  (and the setup's first step) and the overlay say so and point at Online AI or
  a local model; the built-in engine never stands in for an AI engine then.
  The AI engines' non-English output is checked live only (language, accents,
  no labels or wrapping quotes: six lines per language), with no cassettes and
  no chrF gate, and the glossary (`JP | EN`) is English whatever the target.
- A Hugging Face rate limit (HTTP 429) during the first-run download: seen
  once in this run, which ended the first start after three quick tries. It
  now waits `Retry-After` or an exponential backoff (up to 8 tries, 5 minutes
  per endpoint) and the overlay says so; a longer wait stops at once and says
  to start again in a few minutes, and starting again resumes
  ([`rate-limit/`](../verification/phase2/release-qa/rate-limit/), 9/9, nested
  sway against a local mirror that answers 429).

## The gates

Each gate, what passing means, and the check. "matrix" is
`scripts/qa/matrix.sh` (it runs `scripts/e2e/packaging.sh <package>-<desktop>`
per row); every check name below is in the run's `*-results.json`.

| Gate | Passing means | Check |
|---|---|---|
| Install | The package installs and starts: the Flatpak bundle into a fresh user installation (runtime from Flathub), the Nix package into a profile | matrix `ctl_status_answers`; `scripts/qa/uninstall.sh` (`flatpak install --user`, `nix profile install`) |
| Permissions | Capture goes through the desktop's own dialog where there is one, and the app reads only the window picked | matrix on KDE: `portal_picker_shown`, `window_capture_through_portal`; `scripts/qa/gnome.sh`: `portal_dialog_shown`, `capture_is_portal_window_without_overlay` |
| Models | First run downloads OCR and OPUS-MT (134 MB) with progress in the overlay; an interrupted download resumes with an HTTP Range request; every file is SHA-256-checked against `models.toml` | matrix `flatpak-kde` (`IWR_PKG_MODELS=download`): `download_notice_shown`, `downloaded_models_verify`; `scripts/qa/models.sh`: SIGKILL mid-file, `resumed_with_range`, `every_file_verifies` |
| Overlay | Over a fullscreen game; clicks pass through to the game; the game keeps the keyboard focus; the game stays visible beside the bar (no black) | matrix `overlay_is_layer_shell`, `overlay_never_got_a_click` (the game counted the clicks), `game_kept_focus`, `game_visible_beside_*` (luma probes); GNOME `overlay_above_the_game`, `game_keeps_focus` (Mutter's view) |
| Exclusion | OCR never reads the overlay | matrix `window_capture_through_*` (`excludes_overlays`), `ocr_never_read_the_overlay` (every OCR line holds Japanese); X11 run: "no OCR result holds Latin text" |
| Hotkeys | The pause and resume verbs reach the overlay on every desktop (what a compositor key binding runs); XGrabKey on X11 | matrix `ctl_pause`, `ctl_resume`; X11 run: "hotkey (Alt+Shift+A) enters Arrange", "the game never got the hotkey's key" |
| Performance | Idle under a quarter of one core and under 1.5 GB resident; latency p95 per span within the smoke budget | matrix `idle_cpu_under_25_percent`, `rss_under_1500_mb` (`*-idle.json`); `scripts/e2e/latency.sh` (see "Performance") |
| Update | A build from 2026-10-09 writes settings and fills the translation memory; this build keeps the settings and answers from that memory | `scripts/qa/update.sh`: `new_build_kept_the_theme`, `_opacity`, `new_build_reads_the_old_tm` |
| Uninstall | Removing the package removes its files and keeps the user's data as docs/guide/uninstall.md says | `scripts/qa/uninstall.sh` |
| i18n | Japanese and every Settings target language (en, es, pt, fr, de, ru) render with the bundled Noto Sans CJK | `scripts/qa/i18n.sh` (screenshots looked at) |

## The matrix

Native build = the Nix package (`nix build .#iwannaread --builders ''`), run
without the dev shell's fonts and libraries. Flatpak = the bundle built here
(`scripts/packaging/flatpak.sh build bundle install`). Game: `iwr-stimulus`
playing `scripts/e2e/pipeline-vn.txt` fullscreen, or the mini novel
(`iwr-novel`) on GNOME and X11. OPUS-MT, models seeded and verified unless
noted. Load averages are in each `*-meta.json` and `*-idle.json` (3 to 34).

| Desktop | Package | Checks | Capture | Idle CPU, RSS | Evidence |
|---|---|---|---|---|---|
| COSMIC (nested cosmic-comp) | native | **27/27** | ext-image-copy-capture | 2.0 %, 1160 MB | [line 3](../verification/phase2/release-qa/cosmic/packaging-nix-cosmic-05-line-03.png) |
| COSMIC | Flatpak | **5/5** expected refusal: `probe` no backend, `run` exit 3 with the reason | none | | [screen](../verification/phase2/release-qa/cosmic/packaging-flatpak-cosmic-01-no-overlay.png) (empty desktop: nothing drawn) |
| COSMIC | Flatpak + override | **27/27** | ext-image-copy-capture | 0.9 %, 922 MB | [line 3](../verification/phase2/release-qa/cosmic/packaging-flatpak-cosmic-raw-05-line-03.png) |
| KDE (nested KWin 6.7.5, KDE portal) | native | **28/28** | ScreenCast portal (KDE dialog clicked) | 2.0 %, 1080 MB | [dialog](../verification/phase2/release-qa/kde/packaging-nix-kde-01-portal-picker.png), [line 3](../verification/phase2/release-qa/kde/packaging-nix-kde-05-line-03.png) |
| KDE | Flatpak, no models at start | **29/29** | ScreenCast portal (the dialog names the sandboxed app) | 0.6 %, 798 MB | [download](../verification/phase2/release-qa/kde/packaging-flatpak-kde-00b-first-run-download.png), [dialog](../verification/phase2/release-qa/kde/packaging-flatpak-kde-01-portal-picker.png), [line 3](../verification/phase2/release-qa/kde/packaging-flatpak-kde-05-line-03.png) |
| sway 1.12 | native | **27/27** | ext-image-copy-capture | 0.8 %, 960 MB | [line 3](../verification/phase2/release-qa/sway/packaging-nix-sway-05-line-03.png) |
| sway | Flatpak | **5/5** expected refusal | none | | [screen](../verification/phase2/release-qa/sway/packaging-flatpak-sway-01-no-overlay.png) |
| sway | Flatpak + override | **27/27** | ext-image-copy-capture | 0.5 %, 793 MB | [line 3](../verification/phase2/release-qa/sway/packaging-flatpak-sway-raw-05-line-03.png) |
| Hyprland 0.56.2 | native | **27/27** | ext-image-copy-capture | 1.1 %, 962 MB | [line 3](../verification/phase2/release-qa/hyprland/packaging-nix-hyprland-05-line-03.png) |
| Hyprland | Flatpak | **5/5** expected refusal | none | | [screen](../verification/phase2/release-qa/hyprland/packaging-flatpak-hyprland-01-no-overlay.png) (black: nested Hyprland has no wallpaper; the claim rests on the exit status) |
| Hyprland | Flatpak + override | **27/27** | ext-image-copy-capture | 0.7 %, 798 MB | [line 3](../verification/phase2/release-qa/hyprland/packaging-flatpak-hyprland-raw-05-line-03.png) |
| niri 26.04 | native | 21/27: overlay, focus, clicks, ctl, idle pass; capture fails | portal only; nested niri cannot stream | 0.5 %, 460 MB | [error shown in the overlay](../verification/phase2/release-qa/niri/packaging-nix-niri-03-line-01.png) |
| niri | Flatpak | **5/5** expected refusal | none | | [screen](../verification/phase2/release-qa/niri/packaging-flatpak-niri-01-no-overlay.png) |
| niri | Flatpak + override | 21/27, as native | portal only | 0.5 %, 489 MB | [line 1](../verification/phase2/release-qa/niri/packaging-flatpak-niri-raw-03-line-01.png) |
| GNOME 50 (headless Mutter, xdg-desktop-portal-gnome) | native | **13/13** | ScreenCast portal (GNOME's Share dialog) | 6.8 % (the novel autoplays), 1128 MB | [dialog](../verification/phase2/release-qa/gnome/gnome-native-01-portal-picker.png), [translated](../verification/phase2/release-qa/gnome/gnome-native-02-translated.png) |
| GNOME | Flatpak | **4/4** expected refusal ("no layer-shell and no XWayland DISPLAY") | none | | [screen](../verification/phase2/release-qa/gnome/gnome-flatpak-01-no-overlay.png) |
| Xorg (Xvfb + Openbox + picom) | native | 26/27, rerun **27/27**; see "Xorg" | X11 window capture | | [subtitle](../verification/phase2/release-qa/xorg/01-subtitle.png), [hotkey](../verification/phase2/release-qa/xorg/02-hotkey-arrange.png), [novel](../verification/phase2/release-qa/xorg/06-novel.png) |
| Xorg | Flatpak | **4/4** expected refusal ("neither WAYLAND_DISPLAY nor DISPLAY") | none | | [results](../verification/phase2/release-qa/xorg/x11-flatpak-results.json) |
| **Windows 11 (build 26300, a Windows PC)** | native MSVC build, commit `758af7db` | workspace tests 713 passed, 16 failed, 11 ignored (all 16 are `iwr-local-ai` tests: `fake-llama is not built`, see [S7 rerun 2](../spikes/S7-win32-iced.md#second-rerun-2026-12-05-evening-commit-758af7db)); fixed in `ed0a305c` (the tests looked for the fake servers without `.exe`), then `sync.sh test -p iwr-local-ai` on the PC: 57 passed, 0 failed; S7 harness **66/66** including the second-monitor checks (fifth attempt, `-Force` approved for that run, 4K cleared; earlier attempts were stopped by an app window or the idle check), see [S7 attempt 5](../spikes/S7-win32-iced.md#fifth-attempt-2026-12-05-evening-commit-8282fd67--force-6666) | none run | | [checks](../verification/phase3/s7-win32/windows-2026-12-05-m1c/run/checks.txt), [second monitor](../verification/phase3/s7-win32/windows-2026-12-05-m1c/run/shots/06-second-monitor.png) |
| **Fedora 44 KDE Plasma 6.8.4** (VM: KWin 6.8.4, Plasma Login Manager, SELinux enforcing, FedoraWorkstation firewall zone; kernel 7.3.6) | Flatpak from a downloaded bundle, no models at start | **38/38**; see "Fedora" | Capture card (v4l2loopback `iwr HDMI sim`, the console game's screens) | not measured | [download](../verification/phase2/release-qa/fedora/fedora-02-model-download.png), [setup](../verification/phase2/release-qa/fedora/fedora-03-setup-welcome.png), [KDE's shortcut dialog](../verification/phase2/release-qa/fedora/fedora-11-shortcuts-dialog-after-setup.png), [results](../verification/phase2/release-qa/fedora/fedora-results.json) |

Every translating row read and translated the same four lines (e.g.
雨がやっと止んだね。川沿いを歩いて帰ろうか？ → "It's finally stopped raining.
Shall we walk along the river?"); the game counted the three clicks made
through the bar, and the overlay counted none. Screenshots were looked at as
contact sheets: every translating shot shows the game with the bar over it,
none black.

### KDE Flatpak

The first attempt stopped at the first-run download: Hugging Face answered
HTTP 429 to all three tries (1 s and 2 s apart), the overlay said the download
failed, and `run` exited. A HEAD request a few minutes later got 200, and the
rerun downloaded all 9 files, verified each against `models.toml`
(`packaging-flatpak-kde-models-downloaded-verify.txt`) and showed the overlay
4.8 s after launch. OCR ran on the GPU (ONNX Runtime's WebGPU build), median
27 ms. `packaging.sh` now stops waiting as soon as the app has exited, instead
of polling `ctl status` through `flatpak run` for up to 50 minutes.

### Fedora

`scripts/vm/fedora/first-start.sh` plays a first start on the Fedora 44 KDE
VM (the real-card PC's twin): a clean slate (no app, no data, no saved key, KDE has not
seen the shortcuts), the bundle installed from Downloads, the app started from
the application menu. 37 of 37 checks passed twice on 2026-12-04, and 38 of 38
with the Flatpak rebuilt at d34e54f6 and again at 8e526e42 (2026-12-05):

- the 134 MB model download shows its progress in the overlay (`fedora-02`;
  the download takes 6–12 s, and the check `download_bar_is_drawn` keeps only
  a shot in which a pixel probe finds the bar), then the eight-step setup opens: language, preset, a console and its card
  (the fake card lists as "iwr HDMI sim (/dev/video20)", `fedora-05`), who
  translates ("Built in" first; "Online AI" with the OpenRouter key typed into
  the field and saved in the KDE wallet, `fedora-07`), names (the console game),
  the phone, done. Seven steps are counted once "A console" is chosen;
- **no shortcut dialog during the setup; KDE's dialog after it** names all
  four shortcuts (`fedora-11`); OK binds all four; Alt+Shift+A opens and
  closes Arrange through the real GlobalShortcuts portal;
- the card is read and translated with Claude through OpenRouter (the glossary's name in the name box, the dialogue translated, no commentary, no error badge;
  the blocks file held the game's text and is not published);
  the tray item is on the panel; the phone page answers through the firewall;
- the second start skips the setup and translates with the key from the wallet.

The first attempt of this run failed 15 checks, none in the app: the script
still drove the old six-step setup, and a worktree has none of the test tools
the guest reads from `/repo` (`iwannaread ctl`, `iwr-hdmi-sim`, the screens;
`ctl` answered nothing, hence the `integer expression expected` message). The
script now drives the current setup and checks for those files first;
provisioning builds `v4l2loopback` for every installed kernel and fails if
the running one has none. The shots of the translated game show the game's
art, so they are not in the repository (looked at: the menus and the dialogue
translated on the mirror, Arrange with its bar, the second start).

### Local AI in the packages

"Run by iwannaread" with the `llama-server` each package carries (llama.cpp b13007, one pin in `packaging/llama-cpp.toml`; Arch uses its own 1.0.0). Qwen3 0.6B Q4_K_M, the mini novel (the stimulus VN in the Flatpak row). Full report and the limits: [`local-ai.md` "Part 3"](local-ai.md#part-3-llama-server-in-every-linux-package-2026-12-05).

| Package | Where | Result | Evidence |
|---|---|---|---|
| Nix | nested sway | **pass**: the store's `llama-cpp-b13007`, no override, Vulkan mapped, 9 translations by the model, stop and restart, quit leaves no server | [`packaged-nix/`](../verification/phase2/local-ai/packaged-nix/) |
| Flatpak | nested KWin 6.7 | **37/37**: `/app/libexec/llama/llama-server` inside the sandbox, Vulkan mapped, translated by the model | [translated](../verification/phase2/local-ai/packaged-flatpak/packaging-flatpak-kde-20-local-ai-translated.png) |
| Flatpak | Fedora 44 KDE VM | **44/44** (38 + 6, rerun 2026-12-05 with the processor change): no graphics card in the VM, so a stand-in file is refused with "this PC has no graphics card, and only Hy-MT3 1.8B runs without one (on the processor)", no retry, not on the processor, no server left (supersedes the 42/42 "no graphics card found" row) | [notice](../verification/phase2/local-ai/cpu/fedora/fedora-15-local-ai-notice.png), [results](../verification/phase2/local-ai/cpu/fedora/fedora-results.json) |
| .deb | Ubuntu 24.04 VM | **pass** (rerun 2026-12-05 with the processor change): Qwen is refused with the Hy-MT3 reason; **the real Hy-MT3 1.8B, no faked card, ran on the processor** (`--device none -ngl 0 -t 4`, line p50 1.6 s, flagged slow) and translated 3 lines; with a faked device list Qwen translated with `-ngl 999` (supersedes the "same notice as is" result) | [no card](../verification/phase2/local-ai/cpu/packaged-noble/noble-deb-local-ai-1-unavailable.png), [Hy-MT3 on the processor](../verification/phase2/local-ai/cpu/packaged-noble/noble-deb-local-ai-1b-hy-mt3-on-the-processor.png), [status](../verification/phase2/local-ai/cpu/packaged-noble/noble-deb-local-ai-1b-cpu-status.json), [translated](../verification/phase2/local-ai/cpu/packaged-noble/noble-deb-local-ai-2-translated.png) |
| AppImage | Ubuntu 24.04 VM | **pass** (2026-12-05 run, before the processor change: its "no card" result is the old wording; not rerun) | [translated](../verification/phase2/local-ai/packaged-noble/noble-appimage-local-ai-2-translated.png) |
| AUR | Arch VM, headless sway | **pass**: `llama-cpp` and `ggml-vulkan` come with the package; Arch's server takes the app's flags and translated 3 lines (faked card) | [`packaged-arch/`](../verification/phase2/local-ai/packaged-arch/) |
| Nix, nested sway | this host | **pass**: no card (fake list): Qwen refused with the Hy-MT3 reason; Hy-MT3 1.8B on the processor, 19/19 (line p50 2.7 s at load 52 to 64, flagged slow); Ollama suggests `gemma4:e4b-it-qat`, pulled and translating (line p50 0.8 s on the iGPU), 8 of 9 plus the fixed check by hand | [`cpu/nogpu/`](../verification/phase2/local-ai/cpu/nogpu/), [`cpu/ollama-tags/`](../verification/phase2/local-ai/cpu/ollama-tags/) |

The three VM rows ran on Mesa's software Vulkan, not a card; the Nix and Flatpak rows ran on this host's GPU. Ollama and "A server I run" were not shown in the VMs.

### Xorg

`scripts/e2e/x11-run.sh` with the Nix package's binary: the X11 overlay, X11
window capture, the XGrabKey toggle key typed with xdotool (Arrange in and out,
the game never got the key), pause and resume, in place, OCR never reading the
overlay, then the mini novel (3 lines translated). The first run failed one
check, "pause: the overlay still shows line 1's translation": the game's line
changed 40 ms after the pipeline logged `paused`, and the capture loop removed
the old translation from the overlay (`blocks_gone`) before it saw the pause
(`pipeline.jsonl` lines 29 to 31, load 41). The rerun passed 27/27
(`xorg/rerun-results.json`). Not a blocker: reading stayed paused, and the
removed text was a translation of a line no longer on screen.

## The other gates

- **Models** ([`models/`](../verification/phase2/release-qa/models/), 7/7): `iwannaread download-models` into an empty
  directory, killed with SIGKILL once a `.partial` held 4 MB; `iwr-models fetch`
  (the same downloader) resumed it with `Range: bytes=5406054-`; a second
  `download-models` fetched nothing; `iwr-models verify` re-hashed every file.
  The SHA-256 rejection and the server-without-Range cases are covered by
  `crates/models/tests/fault_injection.rs`.
- **Update** ([`update/`](../verification/phase2/release-qa/update/), 6/6): the Nix package of a079f140 (2026-10-09,
  the first package) ran on nested sway, set theme sakura and opacity 0.6
  through `ctl setting`, and filled the translation memory (4 rows). This
  build, on the same `XDG_CONFIG_HOME` and `XDG_DATA_HOME`, kept both settings
  and answered lines from that memory (`tm_hit`). Glossaries did not exist on
  2026-10-09, so their carry-over is not covered; the user's glossary file was
  left untouched. A newer old build (04657ce8, 2026-10-17) does not build as a
  Nix package (`packaging/iwannaread-usb-power-fix` missing from its source
  set, fixed in 1679830c).
- **Uninstall** ([`install/`](../verification/phase2/release-qa/install/), 7/7): `flatpak uninstall --user` removed the app
  and kept `~/.var/app/<id>`; `--delete-data` removed that too; the bundle
  reinstalled. `nix profile install` put the binary and the desktop file in a
  scratch profile and `nix profile remove` took them out. README has a new
  "Uninstall" section saying where each package leaves the user's data.
  The `.deb` (`apt remove --purge`) and the AUR package (`pacman -R`) were
  checked in their VMs on 2026-12-02 to 12-04 ([packaging](packaging.md)).
- **Native packages, rebuilt at 8a9018fb**
  ([`native/`](../verification/phase2/release-qa/native/), [`aur/`](../verification/phase2/release-qa/aur/)):
  - the `.deb` and AppImage on Ubuntu 24.04: install, three lines translated
    (OPUS-MT), remove;
  - the AUR package on Arch (`makepkg` 303 s; `namcap`'s 8 warnings are the
    ones [packaging](packaging.md) explains: dlopen'd dependencies, unused glibc links): installed with `noto-fonts-cjk` and
    `libpipewire`, the models downloaded (129 MB), three lines read and
    translated on headless sway
    ([`arch-pkg-status.json`](../verification/phase2/release-qa/aur/arch-pkg-status.json):
    "I'm sorry. I was on the hill and a strange cat kept me out of the way.",
    [shot](../verification/phase2/release-qa/aur/arch-pkg-guest/03-line-3.png)),
    then `pacman -R` removed the package, its files and its desktop entry
    ([`arch-pkg-after-remove.txt`](../verification/phase2/release-qa/aur/arch-pkg-after-remove.txt):
    package not found, `/usr/lib/iwannaread`, `/usr/bin/iwannaread` and the
    desktop file all gone). The AppImage on that Arch stopped at the missing
    `libpipewire`, see "Not run".
- **i18n** ([`i18n/`](../verification/phase2/release-qa/i18n/), 8/8): the overlay alone on nested sway, the Nix
  package's font, original shown below; the same Japanese line with its
  translation in English, Spanish, Portuguese, French, German and Russian.
  Looked at: accents, ß and Cyrillic drawn, the Japanese original and the
  speaker drawn with Noto Sans CJK. Settings' AI engines in those languages are
  live only: the MT cassettes (`eval/mt/cassettes/`) hold English answers.
- **Performance:** idle cost per run is in the matrix table (0.5 to 2 % of one
  core, 460 to 1160 MB resident; GNOME's 6.8 % had the novel autoplaying).
  OCR per line (p50 over 5 lines): 25 to 54 ms on the CPU, 27 ms on the GPU in
  the Flatpak, 172 ms on KWin's portal frames. Span p95s were not re-measured
  here (`scripts/e2e/latency.sh`, [quality](quality.md) "Latency": detect 80 ms,
  recognize 112 ms, translate 319 ms on 4 cores at load 19 to 27).
- **Latency** ([`latency/`](../verification/phase2/release-qa/latency/),
  commit 8a9018fb, release build, pinned to CPUs 0-3 of a 32-thread Ryzen AI
  Max+ 395, load average 13.5 before and 6.7 after, the mini novel as a
  subtitle with OPUS-MT): p95 per span, against the smoke budgets,

  | Span | n | p50 ms | p95 ms | Budget p95 |
  |---|---:|---:|---:|---:|
  | `capture.frame` | 3735 | 0.1 | 0.3 | 5 |
  | `preprocess` | 106 | 0.1 | 0.4 | |
  | `ocr.detect` | 38 | 10.6 | 47.4 | 300 |
  | `ocr.recognize` | 35 | 18.1 | 31.7 | 400 |
  | `translate` (OPUS-MT) | 31 | 123.4 | 191.1 | |
  | `overlay.layout` | 486 | 0.2 | 0.8 | 10 |

  The same run read 30 of 30 lines (CER 0.0033), none partial, each
  translated once, with the panel on the game every time (7 of 7 checks). The
  numbers are better than the older ones because the machine was less
  loaded, not because the code changed.

## Live AI in every target language

Lane live-langs, 2026-12-05, fixed by lane target-lang the same day. **Before: FAIL** (the Online AI engines translated into
English whatever the target language was). **After: PASS** (every target language, both models).
`iwannaread run --translator openrouter` (default model `anthropic/claude-haiku-5.5`) reads `iwr-novel` on nested sway (one
fresh session per language), the language is set through Settings' own path (`ctl setting language <tag>`, config.toml read
back as `target_language = "<tag>"`, the app logs `switching target language` and `translating target_language=<tag>`),
and 6 lines translate per run. The checks per line: not empty, no Japanese, no speaker label or commentary (`Name:`,
`[Name]`, `Name「`), no wrapping quotes, and in the requested language (function-word and accent counts; Cyrillic share for ru).

| Run | Before (lines in the language, 2026-12-05) | After (all five checks) | After, cost (USD) |
|---|---|---|---|
| en | 6/6 | 6/6 | 0.000197 |
| es | 0/6 (English) | 6/6 | 0.000225 |
| pt | 0/6 (English) | 6/6 | 0.000227 |
| fr | 0/6 (English) | 6/6 | 0.000243 |
| de | 0/6 (English) | 6/6 | 0.000249 |
| ru | 0/6 (no Cyrillic; English) | 6/6 | 0.000369 |
| es, `google/gemini-3.1-flash-lite` | 0/6 (English) | 6/6 | 0.001916 |

After: total cost of the 7 runs $0.0034 (OpenRouter's `cost` per response, logged as `cost_usd`; the limit was $0.10).
Load averages 44 to 85 (`*-run.json`). Both model families answered in the language, so the earlier failure was the
request, not the model.

- **Cause** (before): the system prompt was fixed English (`SYSTEM_PROMPT`: "translate Japanese ... into natural English ...
  Always respond in English"), and nothing in `openai.rs` or `anthropic.rs` read `TranslationRequest.target` (only
  `deepl.rs` did).
- **The fix:**
  - `crates/translate/src/prompt.rs` builds block A for the target (`system_prompt_for`): English instructions that name the
    language ("Always respond in Spanish: the glossary and the notes are in English, but your reply never is"), a reply
    example in it, its register rules (tú/usted, tu/vous, du/Sie, ты/вы, pt: você/o senhor; gender agreement; ¿ ¡; ß and
    umlauts; Cyrillic only), and the honorific policy in its terms (KEEP and DROP).
  - `ContextEngine::set_target` (called by the session's `with_languages`) rewrites block A; a request with no context gets
    the prompt for its own `target` (`Context::for_target`), so Anthropic, OpenRouter, llama.cpp and any OpenAI-compatible
    server all send it, in the request and the cache pre-warm.
  - **The English prompt is byte-identical to before**: `tests/data/system_prompt_en_{keep,drop}.txt` were written from the
    old build, and `the_english_prompt_is_byte_identical_to_the_original` compares `SYSTEM_PROMPT`, the DROP prompt and the
    template's English output to them. The MT replay (`scripts/eval/mt-replay.sh`, 10 floors met, chrF 64.18) and the cer_gates
    (release, real-game and synthetic buckets, `IWR_REQUIRE_OCR_SET=1`) pass unchanged.
- **Names in the glossary.** The glossary (`JP | EN | notes`) and `(New terms: …)` notes stay English whatever the target, so
  the protocol and the cache prefix stay the same. es, pt, fr, de: a person's or place's name keeps its Latin spelling exactly
  (Latin letters are those languages' own; a name respelled per line would drift), and ordinary words or titles in an entry
  are rendered in the language. ru: every name is written in Cyrillic, transcribed from the glossary's Latin spelling by the
  Polivanov system (Sakura → Сакура) and the same every time, with honorifics -сан, -кун, -тян. (The mini novel has no
  glossary; the live runs show the rule only through the unglossed names: Minato → Минато.)
- **The scene-summary prompt stays English** (`SUMMARY_PROMPT`): the summary is internal context, never shown, and the model
  reads English instructions best. It holds the target-language translations as its "source → translation" lines.
- **Two cleaner fixes the live runs needed** (`clean.rs`): French answered in « … » (the contract says no wrapping quotes), so
  `«…»`, `»…«` and `„…“` wrap like `"…"` (a space inside « » too); and a model that mirrored the input's `Name「text」` with the
  name in its own letters (`Hi「…」` for 灯「…」, French, first run) now loses the label like any echoed speaker.
- **The built-in engine** (OPUS-MT) writes English only. Settings: the "Translate into" row (also the setup's first step) says
  under the built-in engine "The built-in engine translates into English only. For Español, choose Online AI or Local AI
  under Engine." (wording since 2026-12-05, when Local AI got its own name) The pipeline says so in the overlay on start (`built_in_target` in the pipeline log), and OPUS-MT no longer
  stands in for an AI engine under a non-English target (it would have shown English under a Spanish setting).
- **Screenshots** (looked at, all 7 in `after/`): each shows the Japanese dialogue box with the overlay's subtitle in the
  language: «Al guardián del faro» (es, gemini), "Ao guardião do farol" (pt, ã ç), « À l'attention du gardien du phare »
  (fr), „An den Leuchtturmwärter“ (de, ä ü), «Смотрителю маяка» (ru, Cyrillic), the English line (en). Accents, German low
  quotes and Cyrillic are drawn. ß did not occur in the six lines (the i18n gate draws it). Some shots catch the game
  mid-typewriter (the box shows 「おじ), so the subtitle is the previous line's.
- Evidence: [`live-langs/before/`](../verification/phase2/release-qa/live-langs/before/) (the failing run, unchanged) and
  [`live-langs/after/`](../verification/phase2/release-qa/live-langs/after/): `results.json` (every check per run),
  `<lang>-lines.jsonl` (original, translation, per-line checks, cost), `<lang>-overlay.png`, pipeline, game and overlay logs.
  The check script gained `no_wrapping_quotes` and the `Name「` label form after the French run, so `before/results.json`
  holds the old four checks.
- Commands (key from the gitignored `.env`, loaded inside the script, never printed; the evidence was grepped for it, none found):

```sh
CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 nix develop -c cargo build -p iwannaread -p iwr-wl-input -p iwr-minigames --bins --examples
for p in es:320 pt:321 fr:322 de:323 ru:320 en:321; do TMPDIR=$PWD/.cache/tmp nix develop -c scripts/qa/live-langs.sh ${p%%:*} ${p##*:} docs/verification/phase2/release-qa/live-langs/after; done
TMPDIR=$PWD/.cache/tmp nix develop -c scripts/qa/live-langs.sh es 322 docs/verification/phase2/release-qa/live-langs/after google/gemini-3.1-flash-lite
nix shell nixpkgs#python3 -c python3 -I scripts/qa/live-langs-check.py $PWD/docs/verification/phase2/release-qa/live-langs/after
```

## Commands

```sh
scripts/packaging/test-tools.sh; nix build .#iwannaread --builders '' -o .cache/packaging/nix-result
nix develop .#flatpak -c scripts/packaging/flatpak.sh build && … bundle && … install
nix develop -c scripts/qa/matrix.sh docs/verification/phase2/release-qa            # 14 runs, displays 300-304
nix develop .#gnome -c scripts/qa/gnome.sh 314 docs/verification/phase2/release-qa/gnome native|flatpak
nix develop -c scripts/qa/x11.sh 312 docs/verification/phase2/release-qa/xorg native|flatpak
nix build 'git+file://<repo>?rev=a079f140…#iwannaread' --builders '' -o .cache/packaging/nix-old
nix develop -c scripts/qa/update.sh 313 docs/verification/phase2/release-qa/update .cache/packaging/nix-old/bin/iwannaread .cache/packaging/nix-result/bin/iwannaread
nix develop -c scripts/qa/models.sh docs/verification/phase2/release-qa/models   # network: Hugging Face
nix develop -c scripts/qa/i18n.sh 313 docs/verification/phase2/release-qa/i18n
nix develop .#flatpak -c scripts/qa/uninstall.sh docs/verification/phase2/release-qa/install
nix develop -c scripts/packaging/flatpak-sources-check.sh
# a first start on Fedora 44 KDE (needs the VM logged in; the checkout must hold .cache/vm/kde/{bin,devenv.sh} and .cache/screens/real-game, see the script's header)
scripts/vm/fedora/run.sh start && scripts/vm/fedora/run.sh login
nix develop -c scripts/vm/fedora/first-start.sh docs/verification/phase2/release-qa/fedora /path/to/.env   # types OPENROUTER_API_KEY from the file
```
