# iwannaread roadmap

A real-time screen translator for visual novels, games, manga and books. **Linux first, then Windows, then macOS.** Everything is built so the later platforms slot in as backends, not rewrites.

Design rationale, sources and benchmarks are in [`reports/Real time screen translator design.md`](reports/Real%20time%20screen%20translator%20design.md). This file is the working checklist: tick items as they land, and don't start a phase until the previous phase's exit criteria hold.

## Ground rules for extensibility

- Platform code lives only behind traits:
  - `CaptureSource` for capture;
  - `OcrEngine` for OCR;
  - `Translator` for streaming translation;
  - `HotkeyProvider` for global hotkeys;
  - iced_layershell's surface API for the overlay and settings windows.

  `core`, `capture`, `vision` and `translate` have no UI dependencies, and no `cfg(target_os)` outside backend modules.
- **The overlay runs on iced_layershell everywhere.** It gets a platform-neutral surface API with two surface kinds (frozen in Phase 2: [`docs/surface-api.md`](docs/surface-api.md), ADR 0002):
  - an overlay surface, described by anchor, margins, layer, keyboard interactivity, input region and output;
  - a sheet for settings: opaque, above the game, keyboard on demand (a topmost window on Win32). No normal window: one over a fullscreen game misbehaved on sway, niri and Hyprland.

  Wayland semantics are the reference. The backends land in this order: Wayland (exists), X11 (also covers GNOME via XWayland), Win32, AppKit. winit is not used for the overlay on any platform.
- Windows and macOS stay compiling from the first commit. CI runs `cargo check` and the core tests there, using stub backends.
- Pin all forks together at exact revisions: playtron-os `iced`, `winit`, `wgpu`, `cosmic-text`, `cryoglyph` and `exwlshelleventloop`. Don't use Playtron product crates such as `icetron-*`.
- Models are never bundled into packages without an entry in `models.toml`: repo, commit, SHA-256 and SPDX licence. CI fails on NC-licensed default models.

## Open decisions

- [x] App licence: GPL-3.0-or-later (2026-12-04; [ADR 0003](docs/decisions/0003-app-licence-gpl-3.0-or-later.md)), so code from LunaTranslator, owocr, Yomitan and the rest may be ported, keeping their notices
- [ ] Hosted LLM relay, so users don't need their own API key: yes or no, and who pays
- [ ] Confirm Windows before macOS after Linux. Proposed because most visual novels are Windows titles, so Windows has the larger audience.

---

## Phase 0: Foundations and Linux spikes

**Status (2026-10-08): done.** Every Linux spike is resolved (passed, or failed with a chosen fallback). Verdicts are in [`docs/spikes/README.md`](docs/spikes/README.md) and evidence in [`docs/verification/`](docs/verification/README.md). CI runs on GitHub are blocked by account billing; you chose the local evidence instead (Linux, Windows under Wine, and native macOS). Nothing in Phase 0 is open. Direct Anthropic and DeepL time to first token (which need keys) moved to Phase 1 as an optional follow-up.

**Setup**
- [x] `git init`, then a Cargo workspace with these crates: `core`, `capture`, `vision`, `translate`, `bus`, `ui`, `app` (plus `surface`, `tools/stimulus`, `tools/wl-input`)
- [x] Workspace `Cargo.toml` pins the playtron-os fork revisions together (one git source per fork, revs locked in `Cargo.lock`; patched crates via `[patch]`)
- [x] Nix flake dev shell with the Rust toolchain, ONNX Runtime, PipeWire, Wayland/X11 libs and mold. There are also `.#gnome`, `.#llm` and `.#flatpak` shells; all four build.
- [x] Draft the `CaptureSource`, `OcrEngine`, `Translator` (streaming deltas) and `HotkeyProvider` traits, with stub implementations for Windows and macOS. All 28 tests pass, including the pixel-exact UI golden snapshot ([tests](docs/verification/phase0/ci/linux-tests.txt), [snapshots](docs/verification/phase0/ui-snapshots/README.md)).
- [x] `tracing` span names fixed in `iwr_core::spans`; `overlay.layout` is emitted today, and the rest arrive with their stages in Phase 1.
- [x] CI tier 1 written ([`ci.yml`](.github/workflows/ci.yml), actionlint-clean):
  - [x] Linux: fmt, clippy `-D warnings`, `cargo deny`, tests. All pass locally ([deny](docs/verification/phase0/ci/cargo-deny.txt)).
  - [x] Windows: the core unit tests (19) **run and pass as Windows executables under Wine**, and the whole app, iced and wgpu forks included, links and runs (`iwannaread.exe probe` → win32) ([evidence](docs/verification/phase0/ci/windows-wine.txt)). The MSVC target also type-checks ([msvc](docs/verification/phase0/ci/cross-check-x86_64-pc-windows-msvc.txt)).
  - [x] macOS, **natively on a Mac** (Apple silicon, macOS 26.6): the whole stack builds, including the iced and wgpu forks; 21 unit tests pass, including the Unix-socket round trip; `iwannaread probe` → appkit ([log](docs/verification/phase0/ci/macos-native.txt)). The panel renders headlessly on Metal within 0.13% RMSE of Linux ([snapshots](docs/verification/phase0/ui-snapshots/README.md)). Running it on the Mac also found a real bug: the probe JSON said `app-kit`. It is fixed, with a regression test.
  - [x] GitHub run: workflows are pushed to `Lightning-Studio-Soft/iwannaread`, but GitHub refused to start any job because of account billing. **You chose (2026-10-08) to accept the local evidence for Phase 0**: the full Linux suite, Windows tests under Wine, and the macOS type-check. Since 2026-12-17 the repository is public and CI runs on GitHub: the first fully green run, Windows and macOS included, is 50177555541 ([docs/phase2/ci.md](docs/phase2/ci.md) "Measured on GitHub").

**iced_layershell groundwork**
- [x] Return an error instead of panicking when `zwlr_layer_shell_v1` is missing. This needed patches to both layershellev and iced_layershell (`.expect()` in `run()`). Verified on Weston ([evidence](docs/verification/phase0/no-panic/weston-no-layer-shell.txt)). The patch to upstream to your fork is in `patches/exwlshelleventloop/`.
- [x] Draft the platform-neutral surface API (`crates/surface`, [`docs/surface-api.md`](docs/surface-api.md)), with the Wayland mapping implemented and used by the overlay.
- [x] The forks build `iced` and `wgpu` for Windows and macOS. **This found a real break:** `iced_winit` didn't compile on any non-Linux target. Fixed by `patches/iced/0001-iced_winit-fix-non-linux-clipboard.patch`.

**Eval sets** (the OCR and first-token spikes need them)
- [x] Synthetic OCR generator: ruby, outlines, pixel fonts, typewriter partials, seed stored per sample. `tools/synth-ocr` generates 360 crops in 9 buckets, and they re-render byte-identically ([samples](docs/verification/phase0/ocr/samples/)).
- [x] About 300 VN lines with reference translations, scored with chrF and MetricX-24 (`eval/mt/`, scorer matches sacreBLEU exactly). Since the target is English, chrF needs no `ja-mecab`. **References are model-authored and pending your review.**

**Spikes.** Each one passes, or it ends with a chosen fallback. S-numbers match the report.
- [x] **Layer-shell overlay** ([report](docs/spikes/overlay-layer-shell.md), [overview](docs/verification/phase0/overlay/overview.png)). It stays above a fullscreen game, is click-through in Reading mode, takes input only on the panel in Arrange mode, never takes keyboard focus, and drags client-side. 18/18 checks on each of:
  - [x] COSMIC
  - [x] KDE (KWin)
  - [x] sway
  - [x] niri
  - [x] Hyprland 0.56.2: 18/18, nested in a headless labwc 0.20.2 on the GPU, under bwrap device hiding ([evidence](docs/verification/phase0/overlay/hyprland-overview.png))
- [x] **S5 · Wayland window geometry** ([report](docs/spikes/S5-wayland-window-geometry.md)). Pixel-exact on COSMIC, KWin, sway and niri. Recommended order:
  1. fullscreen;
  2. XWayland coordinates (not trustworthy under xwayland-satellite, i.e. niri);
  3. compositor IPC (niri only for floating windows);
  4. image search, 17–73 ms;
  5. manual placement.

  Hyprland passes too (`hyprctl clients -j` is exact).
- [x] **Capture** ([report](docs/spikes/capture-without-dialogs.md)).
  - [x] ext-image-copy-capture toplevel on COSMIC and sway, with no dialog. Overlay pixels are absent from window frames (0 of 60,000) and present in output frames. niri and KWin don't offer it, so they use the portal.
  - [x] Portal restore token survives a full restart for **monitor** streams (xdg-desktop-portal-wlr). Window streams get no token from that backend.
  - [x] Portal `WINDOW` persistence on KDE, COSMIC and GNOME, with the picker clicked by **injected input** in isolated sessions ([evidence](docs/verification/phase0/capture/portal-persist/)). All three issue a token and skip the picker on the next run while the game window lives. Across a game relaunch: KDE yes (even after a compositor restart); GNOME yes with a `.desktop` match; COSMIC no (per-instance window identifiers), so COSMIC uses dialog-free toplevel capture.
- [x] **S1 · GNOME fallback** ([report](docs/spikes/S1-gnome-xwayland.md)). Passes on GNOME 48.2, 49.4, 50.4 and 51.0: stays above fullscreen Wayland and X11 games, no focus theft, sharp at 125/150% with native XWayland scaling. Conditions for Phase 2:
  - re-map the window to change its input shape;
  - render at `Xft.dpi/96`;
  - detect blurry 48/49 setups without native scaling.

  The Shell extension fallback is not needed.
- [x] **S2 · Local OCR** ([report](docs/spikes/S2-local-ocr.md)). 50 ms p95 (PP-OCRv6 tiny det + small rec) on a 4-core proxy, with per-bucket CER targets set. Must be re-measured on a real laptop. Corrections:
  - meikiocr's weights are **LGPL-3.0**;
  - the PP-OCRv6 tiny recogniser can't read Japanese.
- [x] **S3 · Time to first token** ([report](docs/spikes/S3-time-to-first-token.md)). Resolved: the local half passes; the cloud half fails, so the fallback is chosen.
  - [x] Local: warm p95 407 ms (≤1 s), Sugoi-14B Q4 on the 8060S via llama.cpp Vulkan.
  - [x] Cloud, Haiku 5.5 via OpenRouter (your key), 300 lines: warm p50 642 ms, **p95 812 ms**. That **fails ≤400 ms**. About 600 ms is server-side; the network is 23 ms. Quality is better than local (chrF 63.3 vs 56.7). **Fallback:**
    - make local the low-latency default;
    - for cloud, request speculatively during the settle window and show translation-memory hits instantly.
  - Direct Anthropic (no gateway) and DeepL were not measured (no keys). This moved to Phase 1 as an optional follow-up.
- [x] **S4 · Flatpak sandbox** ([report](docs/spikes/S4-flatpak-sandbox.md)). **Fails as stated, so the fallback is chosen.**
  - KWin keeps layer-shell inside Flatpak.
  - COSMIC, sway and niri hide layer-shell and capture from sandboxed clients.
  - Ship native packages first. The Flatpak degrades to an `xdg_toplevel` window plus portal capture.
- [x] **Headless Linux CI.** The whole overlay suite passes with no GPU: Xvfb-nested compositors, headless sway with pixman, headless Mutter for S1, PipeWire for the portal tests ([evidence](docs/verification/phase0/headless-ci/summary.md), [`nightly.yml`](.github/workflows/nightly.yml)). It has not yet run on GitHub.

**Exit:** every Linux spike resolved; traits drafted; CI green on all three OSes.

---

## Phase 1: Linux MVP on layer-shell desktops (KDE, COSMIC, wlroots, Hyprland, niri)

**Pipeline**

Library crates landed with their own evidence (reports in `docs/phase1/`). Wiring them into one process, and the exit test, is the pipeline item at the end of this list ([pipeline](docs/phase1/pipeline.md)).
- [x] Capture backends:
  - portal ScreenCast (ashpd + pipewire-rs) with restore tokens;
  - ext-image-copy-capture, written directly (libwayshot exposes neither damage nor timing);
  - damage, frame geometry and window-source flags wired through.

  0 overlay pixels in window frames on COSMIC, sway, Hyprland and the KDE portal ([capture](docs/phase1/capture.md)).
- [x] Five-stage change gate, wired end to end ([pipeline](docs/phase1/pipeline.md)):
  1. OS damage ✓;
  2. 64 px thumbnail diff ✓. On the CPU it takes 0.1–0.6 ms per frame (about 0.2 ms typical, [pipeline](docs/phase1/pipeline.md)), so a GPU version is unnecessary;
  3. settle 150 ms, 1 s cap, extended while text grows ✓;
  4. OCR changed boxes only ✓;
  5. fuzzy dedup (0.65 alphabetic, 0.55 CJK) ✓.

  Library done, with property tests ([vision](docs/phase1/vision.md)).
- [x] OCR on `ort`: PP-OCRv6, meikiocr and the Korean recogniser; line diffs; furigana filter. It matches S2's output and speed, and every CER gate passes ([vision](docs/phase1/vision.md)).
- [x] Self-OCR protection: `SelfOcrGuard` (hashes of every rendered string), and window capture excludes the overlay outright. `OverlayMask` (the last clean pixels) exists in `iwr-vision` with tests, but the pipeline never used it (found in the 2026-12-01 review).
- [x] Translators ([translate](docs/phase1/translate.md)):
  - Claude Haiku 5.5 (`effort: low`, default sampling params);
  - DeepL with `context`;
  - any OpenAI-compatible URL (OpenRouter live; llama.cpp);
  - generation-ID cancellation (a mutation test proves the guard).
- [x] Context engine with the four prompt blocks: static system, glossary, scene summary, recent turns. Prompt caching and cache pre-warm: 20/20 cache hits live, and the requests are append-only.
- [x] SQLite translation memory keyed on NFKC text, speaker and game, with OCR confusables folded in the key ([store](docs/phase1/store-models.md))
- [x] Model downloader: `models.toml`, Range resume, SHA-256 verification, atomic rename, licence gate in CI; 18/18 fault-injection cases pass
- [x] Tier 0 offline fallback: OPUS-MT with the same output ids as transformers on 300/300 lines, used only on timeout
- [x] Hooked-text ingest: Textractor WebSocket on port 6677 and Luna `/api/ws/text/origin`, from Wine/Proton:
  - both projects' real server code (7/7);
  - the real Textractor 5.2.0 app under Wine 11, x86 and x64, hooking a Win32 game: every line exact and in order ([hooked-wine](docs/phase1/hooked-wine.md)), plus a fix so our client closes WebSockets politely, which keeps Textractor's extension alive.

  Proton itself and the LunaTranslator app under Wine are not run.
- [x] API keys stored in the OS keyring (Secret Service; Credential Manager and keychain compile but haven't run)
- [x] The pipeline in one process (`iwannaread run`): capture → gate → OCR → translation → overlay, area mode included, with debug-event latency per stage ([pipeline](docs/phase1/pipeline.md), [evidence](docs/verification/phase1/pipeline/summary.md))

**Overlay and UX**

Evidence: `docs/verification/phase1/overlay/` (43 checks on each of 5 compositors), `docs/verification/phase1/area/` (33 on each of 5, plus 41 on two-monitor sway) and `docs/verification/phase1/shell/` (20, tray in waybar on sway). L1 goldens are in `crates/ui/tests/golden/`.
- [x] Subtitle-bar mode, the default display
- [x] Reading mode (click-through except the grip pill, no chrome) and Arrange mode (border, grip, resize handles, toolbar). Arrange is left on an outside click, "Done", or 6 s idle. **Esc is not possible:** the overlay never takes keyboard focus, by design.
- [x] Routes into Arrange:
  - the grip pill;
  - a global hotkey: portal GlobalShortcuts on KDE and GNOME (bus evidence), or `iwannaread ctl toggle` bound in the compositor on COSMIC, wlroots and niri;
  - the tray item (shell e2e).

  The app maps the hotkey to Toggle, which is unit-tested. The hotkey firing the real overlay on KDE is not run end to end yet.
- [x] Drag and resize; 10 px magnetic snapping to edges, centreline and capture region; guides. **Shift-to-disable is dropped**, because there is no keyboard focus; snapping is only 10 px.
- [x] Non-drag alternatives: a 3×3 position grid, "Over source text", and nudges (`iwannaread ctl nudge DX DY`; arrow keys would need focus)
- [x] Anchor modes: stay, follow window, cover source. With follow, the panel and the area track the game window: the pipeline sends `game-rect` from the capture's window geometry, and the overlay e2e moves the game and checks the panel moves with it (`follow_anchor_tracks_the_game_window`).
- [x] Moving the panel to another monitor hands it to that output's surface. A dropped panel fits its new monitor (a big copy shrinks, keeping its aspect), and it stays visible when a monitor is unplugged or replugged.
- [x] Readability defaults:
  - outlined white text;
  - 50–60% backplate;
  - about 46 px at 1080p, floor 18 px;
  - Noto Sans CJK.
- [x] Stable updates:
  - a 150 ms dip fade: old out, then new in, never two lines at once;
  - append-only streaming (no deltas after `done`);
  - a shimmer only after 400 ms;
  - errors as badges on their own line, never replacing good text.
- [x] Settings sheet with the eight top-level settings, "Show translations" and the theme; everything else under Advanced:
  - a layer-shell sheet on the overlay layer, at the side of the screen away from the bar, so it shows over a fullscreen game on every compositor. As an `xdg_toplevel` it opened behind the game on sway and niri, and took the game out of fullscreen on Hyprland; the status-only check passed anyway, and only the screenshots showed it;
  - it takes keyboard focus only when clicked, stays clear of panels' exclusive zones (waybar's tray stays usable), and closes with its × or Escape;
  - e2e on all five compositors: the sheet's pixels over the game, the game still fullscreen, Escape closes it.
- [x] Themes (added 2026-10-09), in [docs/themes.md](docs/themes.md):
  - ten built-in themes: Midnight (the default, the original colours), Sakura, Yozora, Matcha, Momiji, Umi, Fuji, Washi, Sumi and High contrast;
  - a theme colours the settings sheet (cards, gradient header with an ornament such as Sakura's petals) and the overlay's chrome (backplate tint, speaker names, accent, toolbar). The translated text stays white with its outline in every theme;
  - every built-in theme passes WCAG 2.2 AA, checked by a unit test ([ratios](docs/verification/phase1/themes/contrast.txt));
  - users add their own as `themes/*.toml`, starting from a built-in theme;
  - L1 goldens of the sheet in every theme and the bar in Sakura ([overview](docs/verification/phase1/themes/01-every-theme-sheet.png)); the e2e switches to Sakura on all five compositors (`08b-settings-sakura.png`).
- [x] Settings persist through `iwr-store` (`$XDG_CONFIG_HOME/iwannaread/config.toml`, saved on every change, survives a restart; `ctl setting KEY VALUE`)
- [x] Minimal footprint, nothing jumbled:
  - the subtitle bar hugs its text (speaker inline, tight padding) and sits off the source text;
  - toolbars sit on plates and keep off the source;
  - covering anything hides it (blur, or opaque).
- [x] Blurred backdrops ("Background: Blurred game", the default; "Solid" in settings):
  - our own blur of the captured frame (text under it becomes a smear: contrast 62 → 4 on the e2e);
  - else the compositor's blur through `ext-background-effect-v1` or KDE blur, with the region exactly the backplates (COSMIC, niri, KWin and Hyprland advertise it; sway does not).
- [x] Per-game profiles: display, anchor, geometry, area (relative to the game window) and style, keyed by executable, window class or app id, plus the monitor layout. Saved on change and restored when the game's window shows up again, even somewhere else (shell e2e). The pipeline names the game with `Command::Game`.

**Area mode: translate text where it is** (added 2026-10-08; the example is a fullscreen rhythm game)
- [x] Area picker, from the toolbar ("Select area"), settings, `ctl select`, the hotkey or the tray:
  - on every monitor, with no keyboard focus;
  - drag a box, or click a detected text box;
  - corner handles and a size label;
  - "Whole game window";
  - right-click or Cancel to stop;
  - the hint moves out of the way of the selection;
  - the action bar offers "Translate here", "Translated copy", "Subtitle bar" and "Cancel".
- [x] In place: every block drawn over its original at the same position and size:
  - text fitted by binary search (11–64 px; the block grows downward if even 11 px does not fit);
  - a fill hides the original;
  - the game's text colour is kept when it reaches 4.5:1 contrast;
  - click-through.

  The area follows the game window.
- [x] Translated copy: the area's picture plus its translated blocks, in a panel you can move and resize like the bar:
  - it opens on another monitor when there is one (the largest);
  - on one monitor, in a corner that covers neither the area nor detected text;
  - "Fill screen".
- [x] Pipeline side ([pipeline](docs/phase1/pipeline.md); COSMIC and KDE area runs in [evidence](docs/verification/phase1/pipeline/summary.md)):
  - group OCR lines into blocks (rect and alignment);
  - sample the fill and text colours from the frame;
  - send `blocks` and `block_delta`, and the detector's boxes as `candidates`;
  - hand frames to the copy.
- [x] In place reads only a window capture, which excludes the overlay. On output-only capture it falls back to the copy with a badge (`in_place_refused_on_output_capture`, `refusal_badge_shown` in [cosmic-guard](docs/verification/phase1/pipeline/cosmic-guard.log))
- [x] Fast-changing text (rhythm games): per-block change detection, a 100 ms settle, translation-memory hits shown at once (`known_lyrics_shown_at_once_from_memory`; area p95 135–150 ms from lyric shown to first words). A pixel font that OCR reads slightly differently each time misses the memory, which is expected ([findings](docs/phase1/pipeline.md#what-the-runs-found)).

**Tests**
- [x] L0 (evidence in `docs/verification/phase1/l0/`):
  - proptest invariants: layout bounds and snapping, selection, mapping, the change gate, translation-memory key stability, settings round trips;
  - seven cargo-fuzz targets under ASan (`scripts/fuzz.sh`). Fuzzing found two real bugs, both fixed and kept as regressions: non-finite numbers in control commands made `ctl status` unreadable, and NaN geometry panicked in clamp;
  - Miri with strict provenance on the one piece of product `unsafe`, the PipeWire buffer copy. Miri caught an aliasing error in the first test harness.
- [x] L1: iced simulator snapshots for CJK and Latin text, outline styles and DPI scales: panel (reading, arrange, badge, dip fade, waiting, cover) and area (in place, copy, two pickers), at 2x, plus 1x and 1.5x for the bar and in place. Pixel-exact tiny-skia goldens in `crates/ui/tests/golden/`.
- [x] L2: headless sway, where grim shows the overlay at its anchor and an injected click lands underneath (`scripts/e2e/overlay.sh` and `area.sh`, also on two monitors)
- [x] L3: a stimulus app (VN and rhythm scenes) plus a debug-IPC end-to-end harness (`scripts/e2e/pipeline-all.sh`), and the mandatory "OCR never reads the overlay" regression test: on a window capture OCR never reads a drawn translation, and on an output capture, which does see the overlay, the self-OCR guard rejects the overlay's own text ([cosmic-guard](docs/verification/phase1/pipeline/cosmic-guard.log)).
- [x] CI tier 2, nightly (`.github/workflows/nightly.yml`):
  - e2e: headless sway, Weston, and Xvfb-nested COSMIC, niri and KWin, all in software mode;
  - fuzzing with a time budget, ASan, Miri, and model-download fault injection.

  Mutter joins with the X11 backend (Phase 2): the layer-shell overlay cannot run there. GitHub Actions does not run on this account, so the same commands run locally and the evidence is committed, as agreed.

**Surface API checkpoint**
- [x] **S6 ·** Throwaway Win32 and AppKit overlay prototypes on real Windows and macOS machines, against the draft surface API. Fold what they teach back into the API before X11 builds on it.
  - Win32, under Wine 11 ([S6 Win32](docs/spikes/S6-win32.md), 67/67 and 21/21 checks): topmost, click-through, never activated, per-pixel alpha, two monitors, 144 DPI. Input regions are separate input windows; capture exclusion does not work under Wine.
  - Win32 on real Windows (2026-12-01, a Windows PC: Windows 11 25H2, DWM, monitors at 168 and 96 DPI; [S6 on Windows](docs/spikes/S6-win32-windows.md), 74/74 checks): per-pixel alpha under DWM, topmost re-asserted with the screen following, focus that never moves, mixed-DPI moves with `WM_DPICHANGED`, and `WDA_EXCLUDEFROMCAPTURE` against GDI capture (the input windows need it too). A low-level-hook toggle does not race on Windows; `MA_NOACTIVATE` is still needed. Exclusive fullscreen and WGC/DXGI capture wait for S7.
  - AppKit, on a Mac with macOS 26.6 ([S6 AppKit](docs/spikes/S6-appkit.md), 41/41 checks in the final run):
    - the panel stays above a window and a full-screen app, is click-through in Reading, and never takes focus in any mode;
    - Arrange takes clicks and drags, `sharingType = .none` hides it from capture, and text is sharp at 2x;
    - input regions are a proxy panel per rectangle: `ignoresMouseEvents` toggles race, and `hitTest:` and transparent pixels never pass clicks on;
    - `occlusionState` updates a moment after the window appears (79 ms), so the visibility check waits for it.
  - Folded into the surface API draft, and frozen with it ([ADR 0002](docs/decisions/0002-surface-api-frozen-in-iwr-surface.md) records each change): the coordinate contract, a richer `Output` and `Containing(Rect)`, runtime output changes, auxiliary input surfaces on both platforms with `Exact`/`Emulated`, reported stacking and capture exclusion, `Unsupported` errors, settings as a sheet, and the macOS capture consent. The code changes come with "Freeze the surface API" in Phase 2.

**Exit:** on your COSMIC workstation and on KDE, a VN goes from text on screen to translated text in the overlay within the latency budget, with no self-OCR and no focus theft. The same holds for an area of a fullscreen game shown in place.

"On KDE" means a KDE Plasma 6.7.5 desktop in a VM on the workstation. You decided this on 2026-10-09, because no KDE machine exists, and confirmed that the VM counts.

**Exit met on 2026-10-09 for the local engines** ([pipeline](docs/phase1/pipeline.md), [summary](docs/verification/phase1/pipeline/summary.md)).

**On your COSMIC workstation itself** (the live session, cosmic-comp 1.55.3, two monitors: DP-1 2560×1440 at 150% and HDMI-A-1 3840×2160 at 200%), with `scripts/e2e/pipeline-live.sh`, OPUS-MT, on the final binaries, the game on HDMI-A-1 (the second monitor, 200%):
- VN ([live-cosmic-vn](docs/verification/phase1/pipeline/live-cosmic-vn/)): 30/30 checks. Line shown → first translated words p95 288 ms over 10 new lines, 224 ms for translation-memory hits. (An earlier pass with the game on DP-1 at 150%: 30/30, 240 ms.)
- Area in place over the fullscreen rhythm game ([live-cosmic-area](docs/verification/phase1/pipeline/live-cosmic-area/)): 32/32 checks, p95 157 ms (DP-1 earlier: 169 ms). The original glyphs are covered, and pixels outside the area are unchanged.
- No self-OCR: the capture is the game's window, and no OCR result contained a drawn translation.
- No focus theft: the game kept keyboard focus with the overlay up, every key reached the game, and the overlay received no key or click.

Earlier live runs found the overlay staying on the first monitor while the game was full screen on the second, so the bar was on the wrong screen, and over source it vanished. Fixed (the surface follows its content to another output) and covered by a two-monitor check in `scripts/e2e/area.sh`. Lines advance with Enter there, because the live compositor has no virtual pointer; click-through is shown by the nested runs.

**On KDE**: no KDE Plasma machine is available, so, at your request (and you confirmed it counts for "on KDE"), a full Plasma 6.7.5 desktop in a NixOS VM on this workstation ([scripts/vm/kde](scripts/vm/kde/)). It runs KWin with OpenGL (llvmpipe), SDDM autologin and xdg-desktop-portal-kde, and the same live test:
- VN ([live-kde-vn](docs/verification/phase1/pipeline/live-kde-vn/)): 31/31 checks. Lines advanced by real clicks through the overlay (KWin's fake input), capture through the ScreenCast portal (its picker clicked by the test). Line shown → first translated words p95 266 ms, 221 ms for translation-memory hits.
- Area in place ([live-kde-area](docs/verification/phase1/pipeline/live-kde-area/)): 33/33 checks, p95 164 ms.
- No self-OCR, and no focus theft: no key or click reached the overlay.

That run found a bug: the picker's candidate boxes came only after 30 s when the portal held capture back past the first 3 s. Fixed, with a regression test. Nested KWin 6.7 (`kwin_wayland --virtual`) agrees: 236 ms VN (Sugoi-14B 465 ms), 135 ms area.

The nested COSMIC runs (cosmic-comp 1.9.0) agree with the live ones: p95 222 ms VN, 150 ms area.

The hosted engine is reported only: Claude Haiku 5.5 through OpenRouter had a p95 of 1119 ms. Direct Anthropic and DeepL are deferred to Phase 2.

---

## Phase 2: Linux 1.0 (X11, GNOME, polish, packaging)

**X11 backend in iced_layershell.** The first non-Wayland backend; it proves the abstraction.
- [x] Overlay surface ([report](docs/phase2/x11-overlay.md)): Openbox + picom 29/29, GNOME 50.4 over a fullscreen Wayland game and an X11 game 47/47 each, and `iwannaread run` end to end on Openbox (X11 window capture, translation drawn, hotkey, pause, OCR never reads the overlay) 27/27:
  - ARGB visual;
  - `_NET_WM_STATE_ABOVE`;
  - XShape input region (empty in Reading);
  - an override-redirect mode that re-raises over focused fullscreen windows (the default outside Mutter: Openbox stacks a focused fullscreen window over ABOVE ones).
  - Not on X11 yet: the settings sheet's keyboard, clipboard, cursor shapes, compositor blur, IME, the NVIDIA probe, several monitors, GNOME's top-bar strip (the report's "Not done yet on X11").
- [x] Normal window for settings; DPI via RandR/Xft (docs/phase2/x11-settings.md: keyboard on demand on Openbox and GNOME 50.4, clipboard, cursors, two RandR monitors at scales 1 and 1.5)
- [x] Capture: XComposite window pixmap; XShm root crop with masking ([report](docs/phase2/x11-capture.md)). Window capture followed through move, resize, cover and unmap, root crop with our windows masked, Xft.dpi 192, a mini game, and the pipeline reading a line, on Xvfb + openbox; `iwannaread run` picks it and reads a game window end to end ([x11-overlay](docs/phase2/x11-overlay.md)).
- [x] Hotkeys, with `XGrabKey` through `x11rb` instead of `global-hotkey` (its X11 backend polls every 50 ms): [report](docs/phase2/x11-hotkeys.md). The app picks it on an X11 session with no portal, and in `iwannaread run` on Openbox the toggle-arrange key typed with xdotool entered and left Arrange without reaching the game ([x11-overlay](docs/phase2/x11-overlay.md)).
- [x] GNOME on XWayland: runtime detection picks X11 when layer-shell is absent. GNOME 50.4 headless, with a Wayland and an X11 game: `iwannaread probe` says x11 (`docs/verification/phase2/x11/gnome-*/iwannaread-probe.json`) and the overlay runs managed there ([report](docs/phase2/x11-overlay.md)).
- [x] **Freeze the surface API**, informed by X11 and the Win32/AppKit prototypes ([ADR 0002](docs/decisions/0002-surface-api-frozen-in-iwr-surface.md), [contract](docs/surface-api.md), [report](docs/phase2/surface-freeze.md)): `iwr_surface` specs, outputs and the `SurfaceBackend` trait; the overlay, picker and settings sheet open through it; Win32 and AppKit are stubs that refuse every spec. Ten e2e suites on sway, Openbox and GNOME pass unchanged (shell, area with one and two outputs, area-sync, x11-overlay, x11-run, x11-settings, x11-monitors, x11-gnome, x11-settings-gnome)

**Features**
- [x] Window geometry right, off the frame path, and shown live ([geometry](docs/phase2/geometry.md)):
  - XWayland on nested sway at scale 1 and 2, windowed and fullscreen (4/4);
  - sway outputs turned 90° and 270°, plus a second output, with `Frame::to_logical` landing an OCR box on its pixels (8/8);
  - nested Hyprland unrotated and turned 90° (8/8), after fixing its output rectangle for rotation (unit tests on recorded `hyprctl -j monitors`);
  - KWin in the KDE VM at scale 1 and 2, Wayland and X11, windowed and fullscreen (8 phases against KWin's own geometry and screenshots);
  - sway IPC window events and XWayland ConfigureNotify wake the resolver: moves seen in 5–35 ms with a 5 s cadence (the control: 3.6 s).
  - Not shown: COSMIC with two outputs (nested cosmic-comp makes one output).
- [x] In-place polish (in place itself landed in Phase 1):
  - frosted fills where the compositor offers blur (KWin blur through the fork's layer-shell settings, `ext-background-effect-v1`);
  - vertical (tategaki) source blocks: columns grouped into one block, right to left, the horizontal translation wrapped to the columns and grown across the bubble (model test on a three-column bubble; the Manga preset's synthetic page through a card, every block translated and drawn at 14 px or more; no real manga page yet; [overlay-polish](docs/phase2/overlay-polish.md) "Session 2" and "Session 3");
  - a per-block crossfade: done, frame sequence and checks in [overlay-polish](docs/phase2/overlay-polish.md) "Session 2".
  - Frosted fills: done ([blur](docs/phase2/blur.md)). layershellev binds `ext-background-effect-v1` (patch 0005), blur counts only while the compositor's capabilities include it, and in place textured blocks frost over KWin's blur. KDE VM, KWin 6.7.5: hidden text under a block at 0.159 of the game's detail (0.081 under our frame blur), tint 0.85–0.95, contrast 4.64–4.89; with the effect off, our frame blur and a solid bar. Every part now has evidence. Tategaki source blocks get a horizontal translation, wrapped to the columns' box, never vertical text; no real manga page yet.
- [x] Blur (pulled into Phase 1; see "Blurred backdrops" there):
  - `ext-background-effect-v1`, or KDE blur, where available;
  - self-rendered blur of the captured frame otherwise;
  - always paired with a tint.
- [ ] Auto-contrast to WCAG 4.5:1 (in-place blocks already keep the game's text colour only at 4.5:1); opacity slider ✓; hold-to-peek; history wheel
  - Started ([`docs/phase2/overlay-polish.md`](docs/phase2/overlay-polish.md)): auto-contrast against samples of the captured frame, measured in screenshots on the novel's dark box (15.9:1) and light sky (12.1:1, the tint raised 0.45 → 0.73); in place 5 of 7 rhythm blocks measured at 4.5:1 or more (one test race, one 17 px hint block open). History wheel over the bar, 9/9 e2e checks. Hold-to-peek: `ctl peek`, X11 press/release on Xvfb; the portal's release is compiled, not run live.
- [x] First run under 60 seconds:
  1. target language;
  2. preset card;
  3. permission with a preview of the dialog;
  4. click the game window;
  5. drag a box or auto-detect it.
  - Started: the setup opens on first start with language, PC game or console (and the card), engine (now honestly labelled; API keys saved to the keyring), glossary and phone view, and nothing is captured until it ends ([`docs/phase2/setup.md`](docs/phase2/setup.md), 18/18 in the KDE VM).
  - All five steps are built: preset cards, the permission preview, the window click (under the portal, KDE's own dialog), and the box suggested from the preset. Timed runs to the first translated line ([`docs/phase2/setup.md`](docs/phase2/setup.md) "First run under 60 seconds"): nested sway 41.0 s, X11 46.1 s (15/15 each), the KDE Plasma VM through the real ScreenCast portal 46.6 s (16/16). Under the portal the suggested box is drawn at the screen's corner rather than over the game (the window's position is unknown there); what is read is right.
- [x] Presets: Visual novel, Game, Manga, Books & web, Learning. Each sets the display, the region read, timing, the furigana filter, the original shown and a note for the AI engines; plain descriptions in the setup and Settings. [`docs/phase2/presets.md`](docs/phase2/presets.md): 7 unit tests, and one e2e per preset (VN and Game on iwr-novel, Learning, Manga and Books on still pages through `card:frames:`). The manga mirror's drawing over vertical columns is still poor (see the report).
- [x] Game glossaries (names and terms with fixed translations): a built-in glossary, user TOML files, Settings → GAME → "Names and terms". In every LLM prompt, substituted into OPUS-MT, shown as is in name boxes; speakers paired with their lines in area mode. [`docs/phase2/glossary.md`](docs/phase2/glossary.md): OPUS-MT names fixed on 6/6 lines, live Claude through the whole pipeline, KDE VM console runs 13/13.
- [x] Enter/click-triggered capture (LunaTranslator mode): on X11, Windows and macOS; Wayland has read-now instead. `advanced.read_on` = changes, presses or shortcut. On X11, XInput 2 raw presses (no root): a line is read right after Enter, Space or a click in the game's window and not otherwise, and no key is recorded beyond those. Elsewhere Settings says why, and the read-now shortcut (Alt+Shift+R, `ctl read-now`) reads without taking Enter from the game; capture cards have frames only. [`docs/phase2/read-on-press.md`](docs/phase2/read-on-press.md): X11 live run 15/15, sway 6/6, unit tests. Windows (Raw Input, no admin) is built and ran inside `iwannaread run` on a Windows 11 PC ([`docs/phase3/app-windows.md`](docs/phase3/app-windows.md), 92/92). macOS (Input Monitoring) is built and ran on a Mac as a library, 28/28 ([`docs/phase4/platform.md`](docs/phase4/platform.md)); the app does not call it there until `run` reaches `main`.
- [ ] Local LLM tier via llama.cpp Vulkan with a first-run hardware benchmark. **Ships in 1.0** (2026-12-05; [ADR 0004](docs/decisions/0004-local-ai-ships-in-1.0.md)): the app runs the model itself, chosen in the setup or Settings. Which model per GPU size (2026-12-05 survey on llama.cpp b13007): [`docs/phase2/local-models-2026-12.md`](docs/phase2/local-models-2026-12.md). With no usable graphics card, Hy-MT3 1.8B runs on the processor (2026-12-05; [`docs/phase2/local-ai.md`](docs/phase2/local-ai.md) "Part 5"); the Ollama way suggests the official tags.

**Consoles through a capture card** (added 2026-10-09: a player plays the console rhythm game on a Nintendo Switch)
- [x] Capture-card source: a V4L2 backend in `iwr-capture` (UVC capture cards; YUYV, NV12 and MJPEG, HDMI limited-range colour), a `SourceKind` for external sources (never contains the overlay, not on the PC's screen). Tested through v4l2loopback in the KDE VM with an HDMI simulator, then on a real card. Never opens a device the user did not pick.
  - `V4l2Source` and `iwr-hdmi-sim` ([`docs/phase2/capture-card.md`](docs/phase2/capture-card.md): every line change seen in six v4l2loopback runs, 4–9 ms from the frame on the wire to the frame returned), and the console path end to end ([`docs/phase2/console.md`](docs/phase2/console.md)).
  - On the real card, 2026-10-15 ([`docs/phase2/capture-card.md`](docs/phase2/capture-card.md) "Real hardware"): a Fedora 43 KDE desktop (a 12 GB NVIDIA card), an MS2109 USB 2 stick (MJPEG 1080p60) and a Switch. The Flatpak read the console game's pause dialog exactly (7 lines, OCR 198 ms) and drew it translated in the mirror.
  - Fixed along the way:
    - the card's USB autosuspend (EBUSY; a udev rule, and the error now says what to do);
    - short labels translated without their screen (blocks now carry the rest of the screen; 10/10 rounds right);
    - shortcuts KDE had left with no key;
    - a mirror that stayed empty while the console showed no text;
    - a second start from the launcher now hands over to the running app.
  - The user's trial (2026-10-17, through an HDMI splitter), measured on a recorded menu with `examples/replay.rs`:
    - translation requests 55 → 11 for the same 40 s: per text, never cancelled by a newer read;
    - blocks tracked: no text drawn in a second place ("Help" had jumped 30 px);
    - English not drawn over itself;
    - a live mirror at 28 fps;
    - the card's power-saving fault (its USB controller) explained, with a Fix button behind a password prompt, checked with the real polkit prompt in the Fedora VM;
    - the card retried until it can be read;
    - a close mark and Quit buttons (Alt+F4 cannot reach an overlay);
    - the app starts itself again after its compositor restarts.
  - A second trial (2026-10-17), fixed and checked off the real-card PC with `scripts/e2e/mirror.sh` (the whole app on a folder of frames) and the KDE VM:
    - the mirror flashed (a new 8 MiB image per frame, which iced uploads on a worker and skips drawing until then): one GPU texture overwritten in place; 0 of 40 screenshots blank, 7 of 40 before;
    - an old translation stayed over the next line for 1.2–1.4 s while it typed out: each block's ink is watched on every frame, and its translation goes with the first frame that changes it (1–2 ms);
    - translations were drawn larger than the game's text, in boxes as big as the whole flat region: now no larger than the original line, in a box only as large as the text needs.
  - Faster (2026-10-18): OCR runs on the GPU through ONNX Runtime's WebGPU provider in the Flatpak, and only where Vulkan lists a GPU. On the real-card PC the median read fell from 143 to 71 ms. Here the GPU read the same text as the CPU on all 100 frames ([`docs/phase2/ocr-gpu.md`](docs/phase2/ocr-gpu.md)). Detection on a half-size frame was tried and not adopted: it changed the text read.
  - Not yet: the card's own delay; unplugging tested only with a scripted source; the drawing cost of the live mirror on the real-card PC. On the real-card PC (a948835): the picture shows through OpenGL at 29 fps.
- [x] External-source mode: `iwannaread run --capture card:DEVICE`. No game window, so a translated mirror of the frame (blocks in place) on any monitor, or the subtitle bar. The area picker works on the captured picture.
  - Overlay side done (`ctl external W H`: the mirror, the picker on the mirror, frame-pixel areas; 9 checks on sway, [`docs/phase2/external-source.md`](docs/phase2/external-source.md)). Pipeline side done headlessly (`--capture card:DEVICE`: the frame size instead of a window rect, the whole frame in the mirror by default, whole frames to the overlay; `fake_capture` test with real OCR). Settings chooses the console (GAME: "A console", the card) and switching restarts the pipeline. End to end in the KDE VM ([`docs/phase2/console.md`](docs/phase2/console.md)): a fake console through v4l2loopback, every VN and rhythm line read exactly, translated and drawn in the mirror 273–345 ms after the frame (first line ~700 ms), and on the phone. 11/11 checks per scene.
- [x] Phone view: a LAN web page (token in the URL, a QR code in settings) showing the translations live, for reading beside the TV. Off by default. `iwr-remote` ([`docs/phase2/phone-view.md`](docs/phase2/phone-view.md): 44 tests on Linux and Wine, 101 checks in headless Chromium) and its PHONE group in Settings. The overlay serves it, checked end to end in `area.sh` section 11 ([`docs/phase2/external-source.md`](docs/phase2/external-source.md)). Not tried on a real phone over Wi-Fi yet.
- [x] The real game before the card: the console game's 19 official Switch screenshots played through the fake card in the KDE VM, with OPUS-MT and with Claude (report not published: it shows a commercial game; 13/14 checks each, the strict truth check failing as reported). OCR read 75 of 80 transcribed lines exactly (mean CER 0.9%), and the five misses keep their meaning. Title logos show nothing. Claude gets names, menus and dialogue right, where OPUS-MT invents text, for $0.0094 for all 19 screens. Six fixes along the way, among them: the self-OCR guard no longer drops the game's own English labels through a card, and OPUS-MT shows text with no Japanese as read. The user's own screenshots and a real card are still to come.
  - [ ] Open: when OCR splits a line into a small fragment on a flat chip, the line's room stops at the fragment and unread glyphs stay visible (pixel-font control, since 447f80b; see the report's Limits).
    - The fragment no longer cuts the room (regression test, [`overlay-polish.md`](docs/phase2/overlay-polish.md)). Still open: the pixel-font control's lyric 3, where `flat_room` stops at unread glyphs that reach the margin rows.
- [x] Hardware notes: a card with HDMI passthrough (no lag on the TV, which matters for rhythm games), or a splitter plus a UVC stick. [`docs/phase2/console-hardware.md`](docs/phase2/console-hardware.md), from vendor guides and user reports; the claims marked unverified wait for a real card.

**Quality**
- [ ] More accuracy corpora: a private screenshot set and Manga109-s
  - Started: a commercial game's official screenshots with a transcribed truth (80 lines on 11 screens; the images stay local, the truth and URLs are in `docs/verification/phase2/real-game/`).
- [x] CER gates per bucket ([`docs/phase2/quality.md`](docs/phase2/quality.md) "CER gates"): the nine synthetic buckets of `ocr-synth-v1` (generated in CI from OFL/Apache fonts) and the console game's 80 real lines (local only), each gated at today's edits plus max(2, 10 %); `cargo test -p iwr-vision --test cer_gates`, CI job `quality`. A furigana-ratio mutation failed ja-ruby (38 edits > 12).
- [x] MT eval wired into CI with replayed cassettes ([`docs/phase2/quality.md`](docs/phase2/quality.md) "MT eval from replayed cassettes"): Haiku 5.5 and Sugoi-14B answers to the 300 eval lines replayed through the product's session and OpenAI-compatible client, chrF floors in `eval/mt/gates.json` (Haiku 64.18, Sugoi 56.79 today); a cleaner mutation failed the floor.
- [ ] Latency p50/p95 from tracing spans; CodSpeed microbenchmarks; RAPL power per translated line and at idle ([`docs/phase2/quality.md`](docs/phase2/quality.md))
  - Done: p50/p95 per span from `IWR_SPAN_LOG` on the novel through nested sway (`scripts/e2e/latency.sh`; OPUS-MT, CPUs 0–3, load 19–27: detect p95 80 ms, recognize 112 ms, translate 319 ms), with a 3× smoke budget only, since the shared machine moves p95s by up to 2×.
  - Done in place of CodSpeed: criterion benches for capture copy and conversion, preprocess, change gate, dedup and layout, run in CI without upload. CodSpeed's per-PR comparison needs an account and a token.
  - Open (maintainer): RAPL needs root here (energy_uj is 0400, perf_event_paranoid 2); `scripts/power/rapl.sh` is ready to run with sudo.
- [ ] (From S3, deferred from Phase 1 on 2026-10-09: no direct keys) Measure direct Anthropic and DeepL time to first token. Phase 1 measured only OpenRouter (Claude Haiku 5.5, shown → first words p95 1119 ms), so the hosted tier is reported, not held to the 500 ms budget.
- [ ] Weekly: re-record cassettes against live APIs; a canary that resolves every pinned model hash
  - Done: the canary (`scripts/canary/models.sh`): HEAD, size and LFS SHA-256 for all 37 pinned files nightly, full downloads and hashes weekly (`weekly.yml`); 37/37 resolved on 2026-12-02.
  - Open (maintainer): the re-record needs an API key in CI, which the studio does not keep; `scripts/eval/rerecord-cassettes.sh` and the manual `rerecord.yml` are ready.
- [ ] Device lab, each as both a native build and the Flatpak:
  - COSMIC;
  - KDE 6.6+ (Fedora 44 KDE, Plasma 6.7.5, with the Flatpak in a VM: [`docs/phase2/fedora.md`](docs/phase2/fedora.md));
  - GNOME 48+;
  - Sway, Hyprland and niri;
  - an Xorg session.
  - Run on the 0.1.0 candidate, 2026-12-04 ([release-qa](docs/phase2/release-qa.md)): native and Flatpak on nested COSMIC, KWin, sway and Hyprland, GNOME 50 and Xorg pass (the Flatpak, as documented, only on KWin or with the override; it exits with a reason elsewhere). Open: niri capture (nested niri cannot stream), the Fedora 44 KDE and KDE Plasma VMs, and the `.deb`/AppImage/AUR rebuilt at the candidate.
- [ ] Linux release QA gates: install, permissions, models, overlay, exclusion, hotkeys, performance, update, uninstall, i18n
  - Written down and run, 2026-12-04 ([release-qa](docs/phase2/release-qa.md), `scripts/qa/`): every gate passed where it ran; the Flatpak's stale cargo sources (the build failed at the candidate) fixed and now checked in CI. Open: portal global shortcuts and span latency re-run at the candidate, glossary carry-over across an update.

**Packaging** ([`docs/phase2/packaging.md`](docs/phase2/packaging.md))
- [ ] Flathub (built from source, portals, minimal permissions)
  - Done: the manifest, built from source (ONNX Runtime too, offline) with minimal, justified permissions. Checked on KWin: the first-run model download inside the sandbox, portal capture, and translated lines, 21/21 checks.
  - Inside the sandbox only KWin offers layer-shell (S4). On COSMIC, sway and niri the app exits with a message unless the documented raw-socket override is set.
  - Prepared for Flathub (2026-12-02, [`docs/phase2/packaging.md`](docs/phase2/packaging.md) "Flathub"): `packaging/flathub/` with a `type: git` source builds; three screenshots of the app translating the studio's mini games; `flatpak-builder-lint` on manifest and repo leaves only `appid-url-not-reachable` (the repository is private); `appstreamcli` and `desktop-file-validate` clean.
  - The repository is public with the `v0.1.0` tag (2026-12-18), and `flathub-lint` passes against them apart from the two expected warnings. Left, both the maintainer's: the tag's commit in the manifest's `commit:`, and the submission.
- [x] The real-card PC, Fedora 44 KDE: the Flatpak bundle installed and run on a real Fedora 44 KDE Plasma desktop in a VM built from Fedora's images ([`docs/phase2/fedora.md`](docs/phase2/fedora.md); install steps there). A first start, played by `scripts/vm/fedora/first-start.sh`: 29/29 checks, covering the menu, the model download, the setup, Claude through OpenRouter with the key in KDE's keyring, global shortcuts, the tray, the fake card and the phone view through firewalld. The console test in the Flatpak passed 11/11. Seven fixes came from it, among them the shortcut dialog hidden under the setup and the mirror, the setup offering "Local model" first, Claude needing an Anthropic key, and Claude describing menu text instead of translating it.
  - Also checked: installing by double-click (Discover installs the bundle after two password prompts). The real-card PC has a 12 GB NVIDIA card, and NVIDIA's Wayland Vulkan has reported opaque-only surfaces, which would paint the overlay black. On NVIDIA the app now asks Vulkan first and draws with OpenGL when it must; the fallback was tested on KWin (53/53) and in the Flatpak on Fedora (11/11). Still to run on the real-card PC: `iwannaread probe`.
- [x] AppImage: a conventional build on Ubuntu 22.04 (59 MB; needs glibc 2.35+, the host's GPU drivers and PipeWire). On a clean Ubuntu 24.04 Xfce desktop in a VM it started, downloaded the 134 MB of models with progress in the overlay, and translated 3 lines of the mini VN ([`docs/phase2/packaging.md`](docs/phase2/packaging.md) "AppImage", evidence in `docs/verification/phase2/packaging/native/`). The old nix-appimage bundle, which found no GPU, is retired.
- [x] `.deb`: built on Ubuntu 22.04 (21 MB, `dpkg-shlibdeps` dependencies plus fonts-noto-cjk, Wayland, xkbcommon, Vulkan or EGL). On a clean Ubuntu 24.04 Xfce desktop: `apt install`, the first-run download, 3 translated lines in the overlay, then `apt remove --purge` left none of its files ([`docs/phase2/packaging.md`](docs/phase2/packaging.md) "`.deb`").
- [x] AUR PKGBUILD: `packaging/aur/PKGBUILD` builds the tagged release from git (makepkg in an Arch Linux VM, tested against a local tag of the same commit). namcap: the PKGBUILD clean, the package without errors (8 explained warnings). Installed with pacman, translated 3 lines on headless sway after the first-run download, removed with nothing left ([`docs/phase2/packaging.md`](docs/phase2/packaging.md) "AUR"). The AUR upload waits only on the maintainer's yes: the licence is decided, and the repository is public with the `v0.1.0` tag.
- [x] Nix flake with a NixOS module: `packages.iwannaread` (`nix run .#iwannaread -- run …`, 19/19 checks on COSMIC), `nixosModules.default` (`programs.iwannaread.enable`), and `checks.nixos-module`.
- [x] First-run model download in every package (`iwannaread run` fetches OCR and OPUS-MT, 134 MB, with progress in the overlay)
- [x] GitHub release 0.1.0 (2026-12-18, [v0.1.0](https://github.com/Lightning-Studio-Soft/iwannaread/releases/tag/v0.1.0)): the Flatpak bundle (58.7 MB), the `.deb` (37.1 MB), the AppImage (86.4 MB) and `SHA256SUMS`, built from the tag (the `.deb` and AppImage in an Ubuntu 22.04 VM). Checked before publishing, without running them: each file's checksum; the desktop file and metainfo byte-identical to the tag's; version 0.1.0 dated 2026-12-18 in each; the `.deb`'s dependencies all in Ubuntu 22.04; the Flatpak's permissions equal to the manifest's; no personal paths. A downloaded copy of the `.deb` matches `SHA256SUMS` ([`docs/phase2/packaging.md`](docs/phase2/packaging.md) "Release steps").

**Exit:** Linux 1.0 released, and every release QA gate passes on the Linux device lab.

---

## Phase 3: Windows (Win32 backend)

The backend implements the frozen surface API's `SurfaceBackend` and runs inside iced_layershell like X11; its duties are in [`docs/surface-api.md`](docs/surface-api.md) "Phase 3: what the Win32 backend must implement". The backend is built and ran on a real Windows 11 desktop ([report](docs/phase3/win32-backend.md)); `iwannaread run` works there too ([report](docs/phase3/app-windows.md)). What is left is signing and release, the device lab and the content matrix. Nothing in the Windows package is published yet.

**Spikes**
- [x] **S7 ·** Win32 backend overlay:
  - per-pixel alpha via the DirectComposition swapchain. **Done**, with no patch: wgpu 28 has `Dx12SwapchainKind::DxgiFromVisual`;
  - `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST`, with `WM_MOUSEACTIVATE → MA_NOACTIVATE`. **Done**;
  - Reading/Arrange toggles and re-shows never move focus. **Done**;
  - `WDA_EXCLUDEFROMCAPTURE` holds. **Done** against GDI, Windows.Graphics.Capture (the monitor) and DXGI desktop duplication: with it on, all three read only the game at the panel, the grip and the block, and with it off all three see the overlay ([S7](docs/spikes/S7-win32-iced.md#presentmon-and-capture-exclusion));
  - PresentMon shows no lost independent flip under the overlay. **Done** (2026-12-02, PresentMon 2.6.0, on the 1440p monitor on the RTX at 143 Hz, not the 4K, which has since moved to the iGPU): the novel mini game (DX12 flip model) is `Hardware Composed: Independent Flip` on every frame, alone and under the Reading- and Arrange-mode overlay, with unchanged frame pacing. The game already had an MPO plane alone. An overlay that redraws during play, and setups without a free plane, are not measured.
  - First step on real Windows (2026-12-02, a Windows PC; [S7](docs/spikes/S7-win32-iced.md), 66/66 checks). iced_wgpu with iced_runtime's `UserInterface` (no winit) draws a subtitle panel and an in-place block into a raw `WS_EX_NOREDIRECTIONBITMAP` overlay. Pixel probes match the premultiplied blend, and a capture with exclusion on holds only the game. Reading-mode clicks reach the novel mini game. Focus never moved over 19 toggles and re-shows. A move between the 168 and 96 DPI monitors re-lays out after `WM_DPICHANGED`.
- [ ] Hosted `windows-2025` runners can run WGC capture; if not, use a self-hosted auto-logon box. Not tried: [capture report](docs/phase3/capture.md) "Could GitHub's hosted windows-2025 runners run WGC?" reasons that a hosted runner has no desktop to capture. The `windows-package` workflow runs there but only installs and starts the app, with no capture

**Build**
- [ ] Win32 backend (overlay surface and Settings sheet done; two sub-items open):
  - [x] Overlay surface and Settings sheet: `iwannaread overlay` on a real Windows 11 desktop passes 81 of 81 checks ([report](docs/phase3/win32-backend.md), [`checks.txt`](docs/verification/phase3/win32-backend/checks.txt)). The checks include the click-through hit matrix, focus never moving, the z-order over a fullscreen game and the sheet taking and returning the foreground.
  - [x] Per-Monitor V2 DPI and multi-monitor moves: the overlay moves between a 168 DPI and a 96 DPI monitor and back, with the bar's size following the scale ([`checks.txt`](docs/verification/phase3/win32-backend/checks.txt), screenshots 08 and 09 next to it).
  - [ ] `WM_DPICHANGED` on a window dragged across monitors: the app moves the overlay by opening a surface on the other monitor, so that is the path checked; the backend's own handling is proven in S6 and S7 only ([report](docs/phase3/win32-backend.md) "Not checked yet").
  - [ ] Snapping in the move loop: not built.
- [ ] Capture ([report](docs/phase3/capture.md), runs 21 and 22 at 1f558846, the final code: 31 of 31 each, on a real Windows 11 PC with an HDR primary monitor):
  - [x] WGC per window (through the `windows` crate directly, not `windows-capture`): [`01-window-capture.png`](docs/verification/phase3/capture/run21-secondary-monitor/01-window-capture.png), geometry following moves, resizes and a move to another DPI.
  - [x] Borderless capture on Windows 11: no yellow border, no cursor, client area only; a borderless fullscreen game is the whole frame (same report and run).
  - [ ] HDR tone-mapping: the DXGI fallback converts an HDR monitor's FP16 picture at the SDR white level and was checked with SDR content on the HDR primary ([`02-monitor-dxgi.png`](docs/verification/phase3/capture/run22-primary-monitor/02-monitor-dxgi.png)). Not checked: an HDR game's highlights above SDR white, and WGC's frames of them ([report](docs/phase3/capture.md) "Not checked").
  - [ ] `DirtyRegions`: not used. Damage is found by comparing each frame with the last.
  - [x] DXGI duplication fallback for monitors: [`02-monitor-dxgi.png`](docs/verification/phase3/capture/run21-secondary-monitor/02-monitor-dxgi.png) on both monitors, and `03-overlay-exclude-dxgi.png` beside it.
- [ ] OCR: DirectML execution provider; WinRT OCR as the zero-download fallback. Not started: OCR runs on the CPU on Windows ([report](docs/phase3/app-windows.md)).
- [ ] Hotkeys, tray and the rest:
  - [x] Global hotkeys, through `RegisterHotKey` directly rather than `global-hotkey`: the game does not get the bound combination, held keys, a taken combination coming back keyless while the others stay bound ([hotkeys-tray report](docs/phase3/hotkeys-tray.md), [`checks.txt`](docs/verification/phase3/hotkeys-tray/checks.txt); in the app, [`checks.txt`](docs/verification/phase3/app-windows/checks.txt) of `iwannaread run`, 92 of 92).
  - [x] Tray icon: added and removed, its menu actions reach the app. The menu's commands were posted to the icon's window the way the shell sends them; a real click on the icon and the icon's pixels were not checked ([report](docs/phase3/hotkeys-tray.md) "Not checked").
  - [ ] Optional DWM Acrylic backdrop: not started.
- [ ] Hooked text from native Windows Textractor and Luna
- [ ] L2 window-property tests, on the Windows PC:
  - [ ] `GWL_EXSTYLE` flags: not asserted by a check yet (the window behaviour they give is checked below).
  - [x] `WindowFromPoint` passes through: [`hit-matrix.tsv`](docs/verification/phase3/win32-backend/hit-matrix.tsv).
  - [x] Display affinity is set: every window reports `WDA_EXCLUDEFROMCAPTURE`, in [`checks.txt`](docs/verification/phase3/win32-backend/checks.txt).
  - [x] WGC frames lack overlay pixels: WGC and DXGI captures hold only the game at the panel, grip and block, with the same overlay visible when affinity is off ([capture report](docs/phase3/capture.md) runs 21 and 22, `03-overlay-*` and `04-window-under-overlay.png`).
- [x] `iwannaread run` end to end on Windows, on a real Windows 11 PC, 92 of 92 checks: capture, OPUS-MT and Local AI translation, the overlay, hotkeys, tray, Settings, setup, picker, phone view, read on press, a first start from an empty models folder, the console launcher ([report](docs/phase3/app-windows.md), [`checks.txt`](docs/verification/phase3/app-windows/checks.txt)). Left open: the first-start notice appeared on the secondary monitor, which the test did not capture; capture cards are Linux only.
- [ ] Device lab:
  - [x] Windows 11 x64 with mixed-DPI dual monitors: a 168 DPI and a 96 DPI monitor, in the overlay, capture and app runs above.
  - [ ] HDR: the primary monitor is HDR, but only SDR content was captured (see HDR tone-mapping).
  - [ ] A clean VM with Smart App Control
  - [ ] ARM64
  - [ ] A Windows 10 VM
- [ ] Content matrix: KiriKiri, Ren'Py, Unity, TyranoBuilder, RPG Maker, each in borderless, windowed and exclusive fullscreen. Document that exclusive fullscreen is unsupported. Not started: every Windows run used a test game.

**Ship**
- [x] Installer; sign every PE file, including `onnxruntime.dll`:
  - [x] Installer: an NSIS per-user setup program and a portable .zip (not Velopack or cargo-packager: [ADR 0006](docs/decisions/0006-windows-packages-nsis-no-microsoft-runtime.md)). Built, installed, upgraded over a running app and removed by the `windows-package` workflow on GitHub's windows-2025 runner (run 50678914167, 44 of 44 checks: [check lines](docs/verification/phase3/windows-package/runner-50678914167-checks.txt)) and under Wine ([report](docs/phase3/windows-package.md), [log](docs/verification/phase3/windows-package/wine-test.txt), [screenshots](docs/verification/phase3/windows-package/)). Not tried on a PC someone uses: SmartScreen, Defender, Apps & features on a desktop.
  - [x] Signing of every PE file, as Lightning Studio LLC with Microsoft's Artifact Signing: the four programs, the uninstaller and setup ([report](docs/phase3/windows-package.md) "Signing", [signatures](docs/verification/phase3/windows-package/signed-0.2.0.txt)). `onnxruntime.dll` keeps Microsoft's own signature.
- [x] Code signing: Artifact Signing, from a PC ([report](docs/phase3/windows-package.md) "Signing").
- [ ] Signing in the `windows-package` workflow; Microsoft Store listing; winget. None done ([report](docs/phase3/windows-package.md) "Release steps").
- [ ] Windows release QA gates

**Exit:** Windows release on par with Linux 1.0.

---

## Phase 4: macOS (AppKit backend)

The backend implements the frozen surface API's `SurfaceBackend`; its duties are in [`docs/surface-api.md`](docs/surface-api.md) "Phase 4: what the AppKit backend must implement". The overlay backend is built and ran on a Mac ([report](docs/phase4/appkit-backend.md)), and so did capture, shortcuts, the menu-bar item and read on press ([report](docs/phase4/platform.md)). `iwannaread run` works end to end on a Mac ([report](docs/phase4/app-macos.md)), and a DMG is built and tested by a workflow and on a Mac ([report](docs/phase4/mac-package.md)).

**Spikes**
- [ ] **S8 ·** AppKit backend overlay. Run as the backend's own e2e on a Mac (Apple M5, macOS 26.6): 62 of 62 checks ([report](docs/phase4/appkit-backend.md), [`results.jsonl`](docs/verification/phase4/appkit-backend/mac/results.jsonl)), except the accessory policy, which the spike used and the e2e does not assert:
  - [x] `NSPanel` created with `.nonactivatingPanel`: the game stays frontmost and keeps the keyboard (`game_kept_key_and_active_while_overlay_opened`).
  - [ ] Accessory policy: in the code and in [S6](docs/spikes/S6-appkit.md); no check asserts it.
  - [x] `.screenSaver` level: `overlay_level_1000`.
  - [x] `[.canJoinAllSpaces, .canJoinAllApplications, .fullScreenAuxiliary, .stationary]`: `overlay_collection_all_spaces_fullscreen_aux_stationary`.
  - [x] `orderFrontRegardless`: the panel is on screen over the game without activating (`overlay_window_layer_1000_on_screen`).
  - [x] Never becomes key after hide/show: `overlay_never_key`, and the game frontmost after peek off and on (`game_still_frontmost_after_peek`).
  - [x] Floats over a fullscreen Space on macOS 26: `panel_drawn_over_the_fullscreen_game`, [`07-over-fullscreen.png`](docs/verification/phase4/appkit-backend/mac/07-over-fullscreen.png).
- [ ] Hosted `macos-26` runners can run ScreenCaptureKit from a bash-launched binary. Not tried.

**Build**
- [ ] AppKit backend: overlay surface and normal window; Retina and external displays; Stage Manager.
  - [x] Overlay surface and Settings sheet, on a Retina screen (scale 2): 62 of 62, with screenshots ([report](docs/phase4/appkit-backend.md)).
  - [ ] External displays and a move between screens of different backing scales: the Mac had one screen.
  - [ ] Stage Manager: not checked.
- [ ] Capture ([report](docs/phase4/platform.md), 28 of 28 on the Mac's desktop, [evidence](docs/verification/phase4/platform/)):
  - [x] ScreenCaptureKit window and display capture, the display filter excluding iwannaread's own app (`SCContentFilter(display:excludingApplications:…)`): `01-window-capture.png`, `shares` in `display.jsonl` and `self-capture.jsonl`. Not checked: whether ScreenCaptureKit lists iwannaread itself when it is the real app, which decides whether the exclusion is exact or best effort.
  - [x] `minimumFrameInterval`: set from the frame rate (`crates/capture/src/macos/sck.rs`, unit-tested in `maths`).
  - [ ] Skip `.idle` frames: ScreenCaptureKit's idle frames are not handed on (platform report "Capture"); no run on the Mac isolates it.
  - [ ] `SCContentSharingPicker` first: not used. The app picks a window by click, as on the other systems.
- [ ] TCC UX: a pre-prompt screenshot of the dialog, and handling for the monthly re-consent. Partly: without Screen Recording the error is one sentence naming the setting to change ([`no-permission.jsonl`](docs/verification/phase4/platform/no-permission.jsonl)). The screenshot, the dialog in the app and the re-consent are not done.
- [ ] Swift shim for Vision OCR and Apple `TranslationSession` (headless on macOS 26; language-pack download flow on macOS 15)
- [ ] CoreML execution provider; `NSGlassEffectView` or `NSVisualEffectView` behind the iced content
- [x] Hotkeys and menu-bar item:
  - [x] Global shortcuts, through Carbon `RegisterEventHotKey` rather than `global-hotkey`: five shortcuts fire once with auto-repeat, a second provider is told a key is held ([`platform.jsonl`](docs/verification/phase4/platform/platform.jsonl)). The defaults are Control+Shift because macOS 15 refuses Option+Shift (26.6 binds it).
  - [x] Menu-bar item: shows, its menu opens, each item gives its action ([`04-menu-bar-item.png`](docs/verification/phase4/platform/04-menu-bar-item.png), [`05-menu.png`](docs/verification/phase4/platform/05-menu.png)). The clicks were posted the way AppKit sends them; a real click on it is not checked.
- [x] Read on press: Return, Enter, Space and a click in the game count and nothing else does ([report](docs/phase4/platform.md), `platform.jsonl`, `inject.jsonl`). Without Input Monitoring (clicks only) was not seen.
- [x] `iwannaread run` on macOS and the app wiring of the pieces above: 94 of 94 on a Mac (Apple M5, macOS 26.6), with screenshots and a median latency of 650 ms ([report](docs/phase4/app-macos.md), [evidence](docs/verification/phase4/app-macos/)).
- [x] L2 tests: `ignoresMouseEvents`, level and collection behaviour assertions
  - [x] Done as checks in the Mac e2e: `overlay_ignores_mouse`, `overlay_level_1000`, `overlay_collection_all_spaces_fullscreen_aux_stationary` ([`results.jsonl`](docs/verification/phase4/appkit-backend/mac/results.jsonl)).
- [ ] Device lab: macOS 26 with Retina, an external display and a fullscreen Space; macOS 15. Done: macOS 26.6, one Retina screen, a fullscreen Space. Not done: an external display, macOS 15, an Intel Mac.

**Ship**
- [ ] Developer ID signing, hardened runtime, notarisation (`rcodesign` from Linux CI), stapled DMG. Not done: the DMG (`scripts/packaging/mac.sh`, 50 of 50 checks on a runner and on a Mac) is only ad-hoc signed ([report](docs/phase4/mac-package.md)); signing and notarising need the LLC's Developer ID certificate.
- [ ] Homebrew cask; Sparkle 2 or Velopack updates
- [ ] macOS release QA gates

**Exit:** macOS release on par with Linux 1.0.

---

## Phase 5: Later

- [ ] Learn mode:
  - Yomitan API bridge (`127.0.0.1:19633`);
  - furigana;
  - hover lookup with per-word OCR geometry;
  - texthooker-compatible WebSocket out.
- [ ] Manga mode: manga-ocr download, vertical text, page-batched translation
- [ ] Cloud quality mode: VLM OCR for low-confidence crops; a "re-translate this scene carefully" action with Sonnet 5.5
- [ ] Inpainting for Cover mode on static VN boxes
- [ ] Settings accessibility (AccessKit) and screen-reader support
- [ ] Optional Windows hook helper, signed and released separately
- [ ] **In-game text: the game draws the translation itself.** Research is in [S9](docs/spikes/S9-game-text-replacement.md). It is for single-player PC games only. Online or anti-cheat games (like the console rhythm game, an online gacha app with no PC version) always use the overlay.
  - [ ] **S9 ·** Spike: a Unity test game with BepInEx and XUnity.AutoTranslator under Wine and Proton, calling a stub localhost endpoint. Evidence: in-game screenshots, and a byte-identical directory after restore. Also a small Ren'Py check.
  - [ ] `inject` crate:
    - an `EngineAdapter` trait (detect, plan, apply, restore, extract);
    - a SHA-256 journal and verified restore;
    - an online and anti-cheat deny-list;
    - `inject.toml`, pinning payload URLs with their hashes and licences.
  - [ ] Localhost endpoint in `bus`: XUnity `CustomTranslate` `GET` and a JSON `POST`, a per-game path token, wired to the translation memory, the context engine and `Translator`
  - [ ] Adapters, in order: Unity Mono, then Unity IL2CPP, Ren'Py (`tl/` plus `config.replace_text`), RPG Maker MV/MZ, Godot and KiriKiri
  - [ ] UI: detect, then explain, one-click install, status and one-click restore; and a "game updated, re-apply?" prompt
  - [ ] Never distribute game text: patches stay local, and translation-memory export is off by default
- [ ] Hosted relay, if the decision above says yes
- [ ] Upstream the generally useful patches: graceful layer-shell fallback, the DirectComposition swapchain, the surface API
