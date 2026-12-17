# Testing, Benchmarking, Packaging and Distribution of a Cross-Platform Rust Screen Translator (state as of October 2026)

Research note scope: tool-level guidance for automated test layers, CI matrix, accuracy and latency benchmarking, manual/device-lab matrix, packaging/signing/distribution/updates, and release QA, for a Rust (iced-based) real-time screen translator (capture -> OCR -> translate -> transparent always-on-top click-through overlay) targeting Windows (x64/ARM64), macOS (Apple Silicon/Intel, incl. macOS 26) and Linux (X11, Wayland compositors, gamescope, immutable distros).

Research-process note for the report writer: the shared web-search budget ran out partway through. Everything after that point came from fetching primary documentation URLs directly. A few areas therefore have thinner sourcing than planned. Each one is listed under the relevant "Gaps" subsection.

---

## 1. CI runners (2026) and running GUI, overlay and capture tests headless on each OS

### Takeaway
As of Oct 2026, GitHub-hosted runners cover every target architecture at GA: `ubuntu-24.04`/`-arm`, `ubuntu-26.04`/`-arm`, `windows-2025`, `windows-11-arm`, `macos-26` (arm64) and `macos-26-intel`. The arm64 Linux and Windows runners are free for public repos. None of the standard runners has a documented GPU. Linux Wayland overlay tests can run headless with wlroots (sway) `WLR_BACKENDS=headless`, weston `--backend=headless`, `mutter --headless --virtual-monitor`, `gamescope --backend headless`, or Xvfb for X11. macOS hosted images already pre-grant Screen Recording (kTCCServiceScreenCapture) to `/bin/bash` and the runner provisioner, which makes capture tests on hosted macOS plausible. Windows Graphics Capture (WGC) capture on hosted Windows runners is unverified. Plan for a self-hosted, auto-logon interactive Windows box.

### Cited Findings
**Runner images and labels**
- The runner-images README lists these GA images: Ubuntu 26.04 (`ubuntu-26.04`, `ubuntu-26.04-arm`), Ubuntu 24.04 (`ubuntu-latest`, `ubuntu-24.04`, `ubuntu-24.04-arm`), Ubuntu 22.04 (+`-arm`), `ubuntu-slim`, macOS 26 arm64 (`macos-latest`, `macos-26`), macOS 26 Intel (`macos-26-intel`, `macos-26-large`), macOS 15 (`macos-15`, `macos-15-intel`), Windows Server 2025 (`windows-latest`, `windows-2025`), Windows Server 2022, Windows 11 Arm64 (`windows-11-arm`) and `windows-11-vs2026-arm`. macOS 14 is deprecated. The project supports "at maximum 2 GA images and 1 beta image at a time", and images update weekly — [actions/runner-images](https://github.com/actions/runner-images)
- macOS 26 runners became GA on 2026-02-26. Labels: `macos-26` (arm64), `macos-26-intel` (x64), `macos-26-large` (x64), `macos-26-xlarge` (arm64). A related post covers macOS 14 runner retirement (Oct 1, 2026) — [GitHub changelog](https://github.blog/changelog/2026-02-26-macos-26-is-now-generally-available-for-github-hosted-runners/)
- Runner specs from GitHub docs: public repos get free, unlimited standard runners. ubuntu/windows x64 and arm64 have 4 CPU, 16 GB RAM, 14 GB SSD. macOS arm64 runners have 3 CPU (M1), 7 GB RAM. macOS Intel runners have 4 CPU, 14 GB RAM. Private repos get 2 CPU / 8 GB for Linux and Windows. Linux/macOS have passwordless sudo, and Windows runs with UAC disabled — [GitHub Docs: GitHub-hosted runners](https://docs.github.com/en/actions/reference/runners/github-hosted-runners)
- Windows 11 Arm64 runner images are updated regularly in 2026, e.g. release tags `win11-arm64/20260804.129` — [newreleases.io mirror of runner-images releases](https://newreleases.io/project/github/actions/runner-images/release/win11-arm64%2F20260804.129)
- Windows Server 2025 image contents (version 20260927.275.1): WinAppDriver 1.2.2009.02003, WiX Toolset 3.14.1.8722, InnoSetup 6.7.1, Windows SDK 10.1.26100.7705, Visual Studio 2022 Enterprise 17.14, Rust 1.98.1, LLVM 20.1.8 — [Windows2025-Readme](https://github.com/actions/runner-images/blob/main/images/windows/Windows2025-Readme.md)
- macOS 26 arm64 image (20260907): macOS 26.6.2, default Xcode 26.6, Rust 1.98.1. The readme does not mention SIP, screen resolution or GPU — [macos-26-arm64-Readme](https://github.com/actions/runner-images/blob/main/images/macos/macos-26-arm64-Readme.md)
- Ubuntu 24.04 image (20260927.320.1) includes xvfb, dbus, Docker 28.0.4, Podman 4.9.3 and Rust 1.98.1. The readme lists no weston, sway, pipewire or flatpak, so these must be apt-installed or run in a container — [Ubuntu2404-Readme](https://github.com/actions/runner-images/blob/main/images/ubuntu/Ubuntu2404-Readme.md)
- `aarch64-pc-windows-msvc` was promoted to Tier 1 with host tools in Rust 1.91 (RFC 3817) — [RFC 3817](https://rust-lang.github.io/rfcs/3817-promote-aarch64-pc-windows-msvc-to-tier-1.html); [Phoronix](https://phoronix.com/news/Rust-1.91-Released)

**GPUs**
- GPU-hosted runners (NVIDIA T4) are GA for Linux and Windows, using images from Azure-marketplace partners — [GitHub changelog 2024-07-08](https://github.blog/changelog/2024-07-08-github-actions-gpu-hosted-runners-are-now-generally-available). The 4-core T4 costs $0.052/min on Linux and $0.102/min on Windows. Larger runners require the GitHub Team or Enterprise Cloud plan — [Actions runner pricing](https://docs.github.com/en/enterprise-cloud@latest/billing/reference/actions-runner-pricing)

**Linux headless compositors**
- wlroots env vars include `WLR_BACKENDS` (comma list: `libinput, drm, wayland, x11, headless, noop`), `WLR_HEADLESS_OUTPUTS` (number of outputs), `WLR_LIBINPUT_NO_DEVICES=1` ("not fail without any input devices"), `WLR_RENDERER` (gles2, pixman) and `WLR_RENDERER_ALLOW_SOFTWARE`. The page is an older GitHub mirror, so current wlroots may list more renderers — [wlroots env_vars.md (mirror)](https://github.com/swaywm/wlroots/blob/master/docs/env_vars.md)
- Weston backends are drm, wayland, x11, rdp, vnc, pipewire and headless. The headless backend takes `--width`, `--height`, `--scale`, `--transform` and `--renderer`. `--debug` exposes the weston-screenshooter interface for taking screenshots of outputs, with a security warning. Weston has a kiosk shell — [weston(1)](https://man.archlinux.org/man/weston.1)
- Mutter (GNOME 40+) has a headless native backend with virtual monitors, e.g. `mutter --wayland --headless --virtual-monitor 1920x1080`. Virtual monitors can be screencast via PipeWire — [Phoronix](https://www.phoronix.com/news/GNOME-40-Headless-Virtual); [mutter MR 1698](https://gitlab.gnome.org/GNOME/mutter/-/merge_requests/1698)
- Red Hat's `xwayland-run` / `wlheadless-run` / `xwfb-run` tools run X11 clients in a rootful Xwayland, or Wayland clients on supported headless compositors. `xwfb-run` is a drop-in replacement for `xvfb-run` — [Phoronix](https://Phoronix.com/news/xwayland-run); [xwayland-run README](https://gitlab.freedesktop.org/Conan_Kudo/xwayland-run/-/blob/main/README.md) (README itself not retrievable due to Anubis protection)
- Debian's CI wiki suggests sway with the headless backend, and KDE's KWayland test server, for Wayland GUI CI — [Debian wiki: ContinuousIntegration/GUI](https://wiki.debian.org/ContinuousIntegration/GUI)
- gamescope `--backend` choices: `auto`, `drm`, `sdl`, `openvr`, `headless` ("use headless backend (no window, no DRM output)") and `wayland`. Other options: `-W/-H` output size, `--expose-wayland` ("support wayland clients using xdg-shell") and `-e/--steam` ("enable Steam integration") — [gamescope src/main.cpp](https://github.com/ValveSoftware/gamescope/blob/master/src/main.cpp). Example of headless use: `gamescope -e --backend headless -- steam -tenfoot -gamepadui` — [gamescope issue #1984](https://github.com/ValveSoftware/gamescope/issues/1984)
- gamescope requirements: Mesa 20.3+ for AMD and 21.2+ for Intel. NVIDIA proprietary needs 515.43.04+ with `nvidia-drm.modeset=1`. Super+S saves a screenshot to `/tmp/gamescope_$DATE.png` — [gamescope README](https://github.com/ValveSoftware/gamescope)
- cage is a single-app Wayland kiosk built on wlroots 0.20. It runs nested as a window inside an existing session, or on KMS/DRM from a TTY — [cage](https://github.com/cage-kiosk/cage)
- xdg-desktop-portal requires PipeWire at runtime. Its test dependencies include pytest, libportal, dbusmock and umockdev, and Debian ships an `xdg-desktop-portal-tests` package (dbus-daemon, pipewire, pytest) — [BLFS xdg-desktop-portal](https://www.linuxfromscratch.org/blfs/view/12.3-systemd/x/xdg-desktop-portal.html); [Debian control](https://tracker.debian.org/media/packages/x/xdg-desktop-portal/control-1.22.1ds-1)

**macOS TCC on hosted runners**
- runner-images' `configure-tccdb-macos.sh` pre-grants these services:
  - kTCCServiceScreenCapture to `/bin/bash`, `/opt/hca/hosted-compute-agent`, `/usr/local/opt/runner/provisioner/provisioner`, `/usr/bin/osascript` and `com.apple.Terminal`
  - kTCCServiceAccessibility, kTCCServiceAppleEvents and kTCCServicePostEvent to similar clients
  
  The script does not modify SIP — [configure-tccdb-macos.sh](https://github.com/actions/runner-images/blob/main/images/macos/scripts/build/configure-tccdb-macos.sh)
- TCC tracks Screen Recording per bundle id. `tccutil reset ScreenCapture <bundle-id>` resets the grant — [screenpipe docs](https://docs.screenpi.pe/permissions)
- A third-party note (unverified by Apple docs) says: "macOS keys the grant to the app's code signature, and an ad-hoc signature gets a fresh cdhash on every rebuild, so the grant evaporates". It also says a plain executable does not appear in the Screen Recording list, while an app bundle does — [adom wiki](https://wiki.adom.inc/adom/hd-mac-bootstrap/files/skills/hd-permissions-mac/SKILL.md)
- Bitrise documents modifying TCC from the command line on its macOS CI images — [Bitrise](https://support.bitrise.io/en/articles/9676651-modifying-tcc-framework-from-the-command-line)

**Windows sessions**
- GitLab documents that Windows runners running as a service are in "session 0", where screen resolution is fixed at 1024x768 — a general limitation for UI tests on service-based runners — [gitlab-runner MR 4994](https://gitlab.com/gitlab-org/gitlab-runner/-/merge_requests/4994/commits)
- WGC uses a system picker UI and draws a yellow border around captured items. `GraphicsCaptureSession.IsSupported()` must be checked. Frames carry `SystemRelativeTime` in QPC units. HDR displays may deliver non-BGRA8 formats (use R16G16B16A16_FLOAT) — [Microsoft Learn: Screen capture](https://learn.microsoft.com/en-us/windows/apps/develop/media-authoring-processing/screen-capture)

### Inferences
- **Proposed CI matrix tiers.**
  - **Tier 1, every PR** (all hosted, free for public repos):
    - `ubuntu-24.04` and `ubuntu-24.04-arm`: fmt, clippy, unit/property tests, iced_test simulator and snapshot tests, OCR/translate pipeline tests on fixtures, VCR-replayed MT tests.
    - `windows-2025` and `windows-11-arm`: build plus unit plus iced_test.
    - `macos-26` (arm64): build plus unit plus iced_test.
    - `macos-26-intel` (or `macos-15-intel`): build and smoke tests. Intel coverage is ending, since Tahoe is the last Intel macOS ([Workbrew](https://workbrew.com/blog/what-homebrew-5-0-0-means-for-your-mac-fleet)).
  - **Tier 2, nightly/merge-queue Linux compositor integration**, in a container with Mesa llvmpipe, each job wrapped in `dbus-run-session` plus a pipewire/wireplumber daemon:
    - (a) sway with `WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman`, plus `grim` for screenshots, to test layer-shell placement, transparency and z-order.
    - (b) weston `--backend=headless` (xdg-shell fallback path).
    - (c) `mutter --wayland --headless --virtual-monitor` (GNOME: no layer-shell, so it tests the fallback path).
    - (d) KWin virtual/offscreen (flags unverified, see Gaps).
    - (e) `gamescope --backend headless` (XWayland-in-gamescope path).
    - (f) Xvfb or `xwfb-run` for X11 `_NET_WM_STATE_ABOVE` and input-shape tests.
  - **Tier 3, release candidates on self-hosted or device-lab runners**:
    - Windows 11 x64 and ARM64 machines with auto-logon interactive sessions (not services), for WGC/DXGI capture, `WDA_EXCLUDEFROMCAPTURE`, topmost and click-through tests.
    - A Mac mini with a stable Developer-ID-signed test build.
    - Linux boxes with real NVIDIA, AMD and Intel GPUs plus a Steam Deck.
- On hosted macOS, launch the test binary from `bash` so the TCC "responsible process" is the pre-granted bash or provisioner. Spike this first: whether ScreenCaptureKit and `CGPreflightScreenCaptureAccess()` succeed inside the M1 VM for a bash-launched CLI binary is unverified. If it fails, fall back to a self-hosted Mac where the grant is given once to a stably signed test-harness bundle (Developer ID signature, so the cdhash/designated requirement stays stable across rebuilds).
- Use GitHub T4 GPU runners only if the project is on a Team/Enterprise org. Otherwise run GPU and NPU inference performance tests in the device lab, and keep CI inference on CPU with small quantized models.
- Use the WinAppDriver preinstalled on `windows-2025` only for the settings window. The overlay should be verified through Win32 queries (Section 2), not UIA.

### Gaps
- No authoritative statement found on whether GitHub-hosted Windows runners run the job in an interactive desktop session (vs. session 0), or what their screen resolution is. WGC capture on hosted runners must be tested empirically.
- Could not confirm whether ScreenCaptureKit works inside GitHub's macOS M1 VMs (virtual display, no GPU documented), or whether children of `/bin/bash` inherit the bash/provisioner Screen Recording grant.
- `kwin_wayland --virtual` options could not be verified (man page 404).
- No docs found on non-interactive approval of ScreenCast portal requests in CI: xdg-desktop-portal-wlr chooser config, restore tokens/persist_mode, or `xdg-desktop-portal` with dbusmock for ScreenCast. These need hands-on prototyping.
- Whether weston's headless backend supports wlr-layer-shell was not determined (weston man page has no mention of layer shell).
- Whether MDM/PPPC profiles can pre-grant Screen Recording (vs. only allowing standard users to approve) was not verified from Apple docs.

---

## 2. GUI/E2E testing approaches for a Rust/iced overlay app (simulation, snapshots, accessibility automation, verifying always-on-top, click-through and capture exclusion)

### Takeaway
iced 0.14 (Dec 2025) ships first-class headless testing. The `iced_test` `Simulator` supports click, typewrite, tap_key, find and snapshot. iced 0.14 also has `.ice` end-to-end test files plus an `iced_tester` recorder. However, iced still has no AccessKit integration (issue #552 is open), so accessibility-tree-driven automation (UIA, AT-SPI, AX) cannot see iced widgets. Overlay behaviour therefore has to be verified with OS-level window queries (Win32 styles and display affinity, NSWindow properties, X11 properties, Wayland screenshots) plus a test-only debug/IPC channel, not with UI-automation frameworks.

### Cited Findings
- iced crate versions: 0.14.0 was released 2025-12-07 (requires Rust 1.88, edition 2024). 0.13.1 was 2024-09-19 — [crates.io API](https://crates.io/api/v1/crates/iced)
- iced 0.14.0 release notes list "Headless mode testing" (#2698), "First-class end-to-end testing" (#3059), "Time travel debugging" (#2910), comet devtools (#2879), reactive rendering and hot reloading — [iced 0.14.0 release](https://github.com/iced-rs/iced/releases/tag/0.14.0)
- The `iced_test` crate (docs show 0.15.0-dev on master) is for testing "iced applications in headless mode":
  - `simulator()` creates a `Simulator` exposing `click(selector)`, `find(selector)`, `typewrite()`, `tap_key()`, `point_at()`, `snapshot()` and `into_messages()`.
  - The `Ice` struct is "a shareable, simple format of end-to-end tests" with an `Instruction` enum.
  - `run()` parses `.ice` files from a directory and executes them through an `Emulator`, saving error screenshots plus reproduction files to an `errors/` subdirectory.
  
  Sources: [docs.iced.rs iced_test](https://docs.iced.rs/iced_test/index.html); [Ice](https://docs.iced.rs/iced_test/ice/struct.Ice.html); [iced test/src/lib.rs](https://github.com/iced-rs/iced/blob/master/test/src/lib.rs)
- `iced_tester` (depends on iced_test ^0.14.0) is "a tool to record, edit, and run end-to-end tests for your iced applications" — [docs.rs iced_tester](https://docs.rs/crate/iced_tester/latest)
- iced accessibility issue #552 (opened 2020-10-05) is still open, with no assignee — [iced #552](https://github.com/iced-rs/iced/issues/552)
- AccessKit has adapters for Windows (UI Automation), macOS (NSAccessibility), Unix (AT-SPI over zbus), Android and iOS. There is a winit adapter and an `accesskit_consumer` crate — [AccessKit](https://github.com/AccessKit/accesskit)
- AT-SPI is the D-Bus-based Linux accessibility stack. Dogtail drives apps through it for automated UI testing — [Linux Foundation AT-SPI wiki](https://wiki.linuxfoundation.org/accessibility/atk/at-spi/start)
- WinAppDriver has not been maintained since 2022. The suggested paths are the Appium Windows driver (which still wraps WinAppDriver), FlaUI (C#) or NovaWindows — [Automate The Planet](https://www.automatetheplanet.com/winappdriver-to-appium-migration-guide/); [WebdriverIO Windows](https://webdriver.io/docs/desktop-testing/windows)
- ydotool emulates keyboard and mouse through a `ydotoold` daemon holding a uinput virtual device. It needs root/`/dev/uinput` access, works under X11, Wayland and consoles, and has a keyboard-layout caveat — [ydotool](https://github.com/ReimuNotMoe/ydotool)
- Windows: `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE = 0x11)` shows the window only on the monitor and nowhere else. It was introduced in Windows 10 2004; on earlier versions it behaves like `WDA_MONITOR` — [SetWindowDisplayAffinity](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowdisplayaffinity)
- Windows extended styles:
  - `WS_EX_TOPMOST` ("placed above all non-topmost windows… even when deactivated")
  - `WS_EX_LAYERED`
  - `WS_EX_TRANSPARENT`
  - `WS_EX_NOACTIVATE` (does not become foreground on click; not on taskbar by default)
  - `WS_EX_TOOLWINDOW` (not in taskbar or Alt+Tab)
  
  Source: [Extended Window Styles](https://learn.microsoft.com/en-us/windows/win32/winmsg/extended-window-styles)
- macOS: `NSWindow.ignoresMouseEvents` indicates "whether the window is transparent to mouse events" — [Apple docs](https://developer.apple.com/documentation/appkit/nswindow/ignoresmouseevents). ScreenCaptureKit's `SCContentFilter(display:excludingWindows:)` "captures the contents of a display, excluding the specified windows" — [SCContentFilter](https://developer.apple.com/documentation/screencapturekit/sccontentfilter)
- macOS gotcha: windows using the legacy `NSWindowSharingNone` are inconsistently excluded by ScreenCaptureKit. In Apple's sample they are hidden until a filter is toggled, and QuickTime (SCK-based) captures them immediately. Apple DTS said "engineering teams need to investigate" (Nov 2025, FB21115847) — [Apple forum 808016](https://developer.apple.com/forums/thread/808016)
- Wayland: wlr-layer-shell is at version 5, with layers background/bottom/top/overlay and keyboard_interactivity none/exclusive/on_demand. Support per compositor: Hyprland 0.52.1 (v5), KWin 6.7 (v5), Sway 1.11 (v4). Mutter (GNOME) is marked unsupported — [wayland.app wlr-layer-shell](https://wayland.app/protocols/wlr-layer-shell-unstable-v1)
- gamescope's XWayland API (as exposed by OpenGamepadUI) includes `set_external_overlay(window_id, value)`, `set_overlay`, `set_main_app`, `set_input_focus`, `has_overlay`, `focused_window`, `focused_app` and `request_screenshot()` — [OpenGamepadUI GamescopeXWayland](https://opengamepadui.readthedocs.io/en/latest/class-reference/GamescopeXWayland/)

### Inferences
- **Proposed test layers**:
  - **L0, pure Rust unit and property tests**: text normalization, OCR post-processing, region diffing and dedup, overlay layout/line-wrapping, settings and hotkey parsing, translation cache.
  - **L1, iced_test Simulator** for every view: settings window and the overlay content view rendered with fixed fonts. Use `snapshot()` golden images for the overlay's text rendering (CJK and Latin fonts, outline/shadow styles, DPI scales). Check `.ice` files into the repo, record them with `iced_tester`, and run them in Tier-1 CI on all three OSes.
  - **L2, platform window-property tests** (real windowing; Tier 2/3):
    - Windows: assert `GetWindowLongPtr(GWL_EXSTYLE)` has TOPMOST|LAYERED|TRANSPARENT|NOACTIVATE|TOOLWINDOW. Assert `WindowFromPoint(center_of_overlay)` returns the underlying test window (true click-through). Assert `GetWindowDisplayAffinity == WDA_EXCLUDEFROMCAPTURE`. Capture the screen with WGC/DXGI and assert overlay pixels are absent while visible on the monitor.
    - macOS: assert `ignoresMouseEvents`, window level and collection behaviour. Use `CGWindowListCopyWindowInfo` to read layer and ordering. Verify the app's own SCK capture uses `excludingWindows:` with the overlay's SCWindow. Do not rely on `sharingType = .none` given the SCK inconsistency.
    - X11/Xvfb: check `_NET_WM_STATE_ABOVE` via `xprop`, and an empty input shape via `xwininfo -shape`. Then synthesize a click with `xdotool` at overlay coordinates and assert the underlying client got it.
    - Wayland (headless sway): check that the overlay appears in a `grim` screenshot at the expected anchor and layer. Spawn a test client underneath and inject a pointer click (virtual-pointer or ydotool with libinput backend), then assert the client underneath received it (empty input region).
    - gamescope: assert the overlay atom is set and that `has_overlay` is true.
  - **L3, pipeline E2E with a "stimulus app"** (Section 4) that renders known strings and asserts the translator's output via a test-only IPC/debug endpoint (e.g. a local socket emitting JSON events: frame captured, OCR text, translation, overlay presented, with monotonic timestamps). This replaces the missing accessibility tree.
  - **L4, OS UI automation, limited**: Appium/WinAppDriver or dogtail only for native dialogs the app spawns (file pickers, portal dialogs, permission prompts), and macOS AppleScript/`osascript` (pre-granted AppleEvents/Accessibility on hosted runners) to dismiss or inspect system prompts.
- Treat "overlay excluded from own capture" as a first-class correctness test on every platform. If the overlay leaks into capture, OCR reads its own translation and creates a feedback loop. On platforms with no exclusion mechanism (some Wayland portals, X11 root capture), the app must mask its own overlay rectangles before OCR. Add a regression test that renders a translation overlay over a fixture and asserts the OCR output does not contain the overlay text.
- If iced gains AccessKit later (watch #552), add an AT-SPI/UIA layer. Until then, budget no effort for accessibility-tree automation of iced widgets.

### Gaps
- Snapshot internals were not visible in the docs fetched: which renderer `Simulator::snapshot()` uses (tiny-skia vs wgpu), storage paths, and hash vs image comparison. Read `iced/test/src` directly.
- I did not verify whether iced (or the iced_layershell fork) exposes raw window handles needed for the Win32 and NSWindow property assertions. That belongs to the UI-framework research.
- I found no sources for the exact gamescope X atom names (e.g. `GAMESCOPE_EXTERNAL_OVERLAY`) or their semantics. The OpenGamepadUI docs list methods without descriptions.

---

## 3. Test fixtures and accuracy metrics for the OCR -> translate pipeline (synthetic data, datasets/licensing, CER, MT metrics, LLM-judge, recorded API responses)

### Takeaway
Build a three-tier fixture corpus:
1. Synthetic, ground-truth-exact renders of Japanese text (vertical/horizontal, furigana, outlines) over game-like backgrounds. manga-ocr's HTML/Chromium-based generator is a proven pattern.
2. A private corpus of real VN, game, e-reader and browser screenshots with hand-labeled ground truth.
3. A license-limited academic corpus (Manga109-s) used only where its terms allow.

Score OCR with CER after normalization. Score translation with chrF (sacreBLEU, with signatures) plus a neural metric. Use MetricX-24 (Apache-2.0) and/or COMET-22 as the commercially usable neural metric. xCOMET checkpoints are CC-BY-NC-SA, so use them only for non-commercial evaluation unless licensed. LLM-as-judge (GEMBA-MQM style) is optional, with documented caveats. Use rvcr-style cassettes to make cloud-MT tests deterministic.

### Cited Findings
- manga-ocr's synthetic pipeline works in four steps:
  1. Text from the CC-100 corpus or random text, truncated or split into lines, with random furigana added.
  2. Rendering on a transparent background with an HTML engine (html2image, which wraps headless Chrome/Chromium), supporting vertical and horizontal text and tate-chū-yoko.
  3. Background images taken from a dataset.
  4. Composition, optionally drawing a speech bubble.
  
  Throughput is about 17 min per 10,000 images on 16 threads — [manga-ocr synthetic_data_generator](https://github.com/kha-white/manga-ocr/tree/master/manga_ocr_dev/synthetic_data_generator)
- manga-ocr is Apache-2.0 and acknowledges the Manga109-s and CC-100 datasets — [manga-ocr](https://github.com/kha-white/manga-ocr). Its targets include vertical/horizontal text, furigana, text over images, many fonts and low-quality images, and it recognizes multi-line text in one pass — [HF model card](https://huggingface.co/kha-white/manga-ocr-base). A Rust port exists — [manga-ocr-rs](https://docs.rs/manga-ocr-rs)
- meikiocr is "high-speed, high-accuracy, local OCR for Japanese video games":
  - Models: `meiki.text.detect.v0` and `meiki.txt.recognition.v0` on Hugging Face, in ONNX format.
  - Limits: at most 64 boxes per image and 48 characters per line. Vertical text is in beta.
  - Project license is Apache-2.0, and the models are "freely available under permissive licenses".
  - The README shows accuracy-vs-latency plots but does not name its evaluation dataset.
  
  Source: [meikiocr](https://github.com/rtr46/meikiocr)
- Manga109: 109 volumes (94 authors, 21,142 pages) with more than 500k annotations, made available with author permission for academic use. "Further permission was obtained for a subset of the dataset for industrial use" (Manga109-s) — [Manga109 annotations paper, arXiv 2005.04425](https://arxiv.org/abs/2005.04425); [hyper.ai dataset summary](https://hyper.ai/en/datasets/16677)
- sacreBLEU provides BLEU, chrF, chrF++ and TER. Its `ja-mecab` tokenizer "tokenizes Japanese inputs using the MeCab morphological analyzer". It emits reproducibility signatures: "It's strongly recommended to share these signatures in your papers!" — [sacreBLEU](https://github.com/mjpost/sacrebleu)
- COMET models:
  - Default reference-based model: `Unbabel/wmt22-comet-da`.
  - `XCOMET-XL` (3.5B) and `XCOMET-XXL` (10.7B) also identify error spans.
  - Reference-free models: `wmt22-cometkiwi-da` and `wmt23-cometkiwi-da-xl`.
  - CLI: `comet-score -s src -t hyp -r ref`.
  - Licenses vary per model (see the `LICENSES.models` file).
  
  Source: [Unbabel/COMET](https://github.com/Unbabel/COMET)
- XCOMET-XL is licensed CC-BY-NC-SA-4.0 and gated (contact info required). Commercial use requires Unbabel authorization. It covers Japanese via XLM-R XL — [HF: Unbabel/XCOMET-XL](https://huggingface.co/Unbabel/XCOMET-XL)
- MetricX-24 hybrid models come in XXL, XL and Large (plus bfloat16 variants), e.g. `google/metricx-24-hybrid-xl-v2p6`. They work with or without a reference (QE mode uses an empty reference). Scores fall in [0, 25], lower is better. WMT'24 evaluation included Japanese-Chinese. Apache-2.0 license — [google-research/metricx](https://github.com/google-research/metricx); [MetricX-24 paper](https://arxiv.org/abs/2410.03983)
- GEMBA-MQM (Kocmi and Federmann, Oct 2023, WMT23) uses GPT-4 with fixed three-shot prompting to mark MQM error spans without references. It achieved SOTA system-ranking accuracy. The authors "advise caution when using it in academic works" because it relies on a proprietary model — [arXiv 2310.13988](https://arxiv.org/abs/2310.13988)
- rvcr is record-and-replay middleware for reqwest (via `reqwest_middleware`). It stores cassettes of interactions and has Record and Replay modes — [rvcr docs](https://docs.rs/rvcr). `reqwest-vcr` (v0.4.0) is an alternative — [depscope: reqwest-vcr](https://depscope.dev/pkg/cargo/reqwest-vcr)

### Inferences
- **Synthetic generator.** Re-implement the manga-ocr approach (headless browser renders HTML with `writing-mode: vertical-rl`, `<ruby>` furigana and CSS `-webkit-text-stroke`/`text-shadow` for game-style outlines) or a pure-Rust text renderer, and composite onto backgrounds. Backgrounds should include CC0 game-like scenes, gradients, textboxes with semi-transparent fills, and VN-style name plates. Sweep:
  - font families: Mincho, Gothic, rounded, pixel/bitmap fonts at 1x/2x
  - sizes from 10 to 48 px, and DPI scale 100/125/150/200%
  - JPEG/H.264-like artifacts, ruby on/off, horizontal/vertical, mixed JP+EN, emoji and symbols
  - partially revealed "typewriter" text (VN text animation), which tests stability and dedup logic
  
  Store the generator seed and parameters with each sample so failures are reproducible.
- **OCR metrics.** Report CER after NFKC normalization, plus separate CER with and without furigana. Also report line-level exact-match rate and detection recall/precision at IoU 0.5. Gate CI on CER regressions per bucket (e.g. "vertical+furigana", "outlined text over busy background"), not just the global mean.
- **Translation metrics.** For each fixture keep a source, a human reference (or a reviewed LLM reference), and the pipeline output. Compute:
  - chrF (sacreBLEU, record the signature)
  - MetricX-24 hybrid (commercial-friendly)
  - COMET-22 (check `wmt22-comet-da` license in LICENSES.models before commercial use)
  - optionally xCOMET for internal non-commercial benchmarking only
  
  Use LLM-as-judge (MQM-style prompt, fixed model version, temperature 0) only as a secondary signal for ranking engines and prompts, never as the sole CI gate.
- **Golden-file regression for cloud MT.** Wrap every HTTP translator (DeepL, Google, OpenAI-compatible, Anthropic, etc.) with rvcr:
  - CI runs in Replay mode with redacted auth headers.
  - A weekly scheduled job runs Record mode against live APIs and diffs metric scores, not exact strings, to detect provider drift.
  - Local and offline models should be pinned by model hash and tested with exact-output goldens at temperature 0 / greedy decoding, with tolerance for platform float differences (CPU vs GPU).
- Keep real VN, manga and e-reader screenshots out of the public repo (copyright). Store them in a private bucket and pull them in CI via secrets. Respect Manga109-s terms: no redistribution, and only the permitted usage class.

### Gaps
- Could not retrieve the official Manga109 terms page (TLS certificate mismatch on manga109.org). Exact Manga109-s volume count and permitted commercial uses are unverified.
- No public "visual novel screenshot OCR dataset" with clear licensing was found, and owocr's test sets were not located. ICDAR 2019 MLT (which includes Japanese) could not be fetched (certificate error), so its license is unverified.
- The license of `wmt22-comet-da` (vs xCOMET) was not confirmed. Check the COMET `LICENSES.models` file.

---

## 4. Latency and power measurement methodology (E2E "photon-to-translation", tracing, microbenchmarks, budgets and CI gates, battery impact)

### Takeaway
Instrument every pipeline stage with `tracing` spans, using tracing-tracy in development and a Chrome/Perfetto JSON exporter in CI. Measure end-to-end latency with a stimulus app that timestamps text on a shared monotonic clock, and detect overlay presentation via a debug IPC event and, in the device lab, by external capture. Use divan or criterion microbenchmarks run through CodSpeed's simulation mode for low-noise PR regression gates. Keep wall-clock E2E budgets on fixed self-hosted hardware only. Measure power with RAPL (Linux), `powermetrics` (macOS) and battery discharge on handhelds.

### Cited Findings
- tracing-tracy:
  - Setup is `tracing_subscriber::registry().with(tracing_tracy::TracyLayer::default())`.
  - Features: `enable`, `ondemand` ("start collecting traces only when a server connects"), `manual-lifetime`.
  - `verify` adds about 50% overhead for 0-callstack-depth spans.
  - Limits: spans cannot cross threads, and out-of-order span operations aren't supported.
  - "Tracy is ultimately a profiling, not an observability, tool". It may broadcast discovery packets and expose data on the network, so gate it behind a feature in release builds.
  
  Source: [tracing-tracy docs](https://docs.rs/tracing-tracy/latest/tracing_tracy/)
- CodSpeed for Rust has compatibility layers for Divan (recommended), Criterion.rs and libtest bench, via `cargo-codspeed`. Modes are Simulation (default; simulated CPU for consistent measurements), Walltime and Memory — [CodSpeed Rust docs](https://codspeed.io/docs/benchmarks/rust)
- WGC capture frames carry `SystemRelativeTime` (QPC) "that can be used to synchronize other media elements" — [Microsoft Learn: Screen capture](https://learn.microsoft.com/en-us/windows/apps/develop/media-authoring-processing/screen-capture)
- Linux RAPL energy counters are exposed in powercap sysfs (`/sys/devices/virtual/powercap/intel-rapl/intel-rapl:0/energy_uj`, with core and uncore subzones). `energy_uj` is in microjoules, and `max_energy_range_uj` gives the wrap range — [kernel powercap docs](https://www.kernel.org/doc/html/latest/power/powercap/powercap.html)
- macOS `powermetrics` (requires root) has samplers `tasks`, `cpu_power`, `gpu_power` and `ane_power`, plus `-i` interval, `-n` count and `-f plist`. `--show-process-energy` is a "rough proxy for the total energy the process uses, including CPU, GPU, disk io and networking" — [ss64 powermetrics](https://ss64.com/mac/powermetrics.html)
- Intel Power Gadget's former Intel developer page now redirects to Intel's 404 handler, so the tool appears withdrawn — [Intel URL](https://www.intel.com/content/www/us/en/developer/articles/tool/power-gadget.html) (observation: HTTP 301 to 404Redirector)

### Inferences
- **Stage spans with standard names**: `capture.frame` (with source timestamp), `capture.copy_to_cpu`, `preprocess` (diff/crop/scale), `ocr.detect`, `ocr.recognize`, `translate` (with `cache_hit` and `provider` fields), `overlay.layout`, `overlay.present`. Export per-run JSON and compute p50/p95/p99 per stage.
- **E2E harness ("photon-to-translation")**:
  - A stimulus app (an iced or plain window) displays a fixture string at T0 and records T0 on the platform monotonic clock (QPC / `mach_absolute_time` / `CLOCK_MONOTONIC`).
  - The translator under test emits debug-IPC events with the same clock: `frame_captured(t, frame_ts)`, `ocr_done`, `translation_done`, `overlay_presented`.
  - Metrics: E2E = `overlay_presented - T0`; capture latency = `frame_ts - T0`, using WGC `SystemRelativeTime` on Windows.
  - For true display-side latency in the device lab, add an independent observer. Either a second process captures the screen and detects overlay pixels (excluded windows will not appear, so use a camera, or temporarily disable exclusion in a test build), or a high-speed phone camera / photodiode setup is used for spot-checks.
- **Budgets to propose** (to be calibrated on reference hardware):
  - Separate budgets for (a) local OCR plus cached translation, (b) local OCR plus local MT, and (c) cloud MT.
  - Track cold start (model load) separately from warm.
  - Track idle-overhead budgets: CPU% and wakeups per second when the screen is unchanged. These matter most for handhelds.
- **Regression gates**:
  - PR gate: CodSpeed Simulation-mode on microbenches. Candidates: preprocessing (image diff, scaling), tokenization, OCR post-processing, layout, and a small ONNX inference with a tiny model.
  - Nightly gate on a dedicated self-hosted machine: wall-clock E2E p95 must stay within X% of a rolling baseline.
  - Avoid wall-clock gates on shared hosted runners.
- **Power tests**: run a fixed 10-minute scenario (a VN auto-advancing text every 3 s) under three conditions: (1) app off, (2) app on with no text changes, (3) app on translating. Measure:
  - Linux: RAPL `energy_uj` deltas.
  - Steam Deck (AMD): battery discharge via `/sys/class/power_supply/BAT*/power_now`, cross-checked with MangoHud-style readouts.
  - macOS: `powermetrics --samplers tasks,cpu_power,gpu_power,ane_power --show-process-energy`.
  - Windows: battery-report discharge (method unverified, see Gaps).
  
  Report Joules per translated line and idle mW overhead.

### Gaps
- I found no source for a current Windows per-process energy measurement method (e.g. `powercfg /srumutil` or Energy Estimation Engine). Search budget was exhausted.
- I did not verify whether AMD CPUs (Steam Deck APU) expose RAPL through the same powercap interface on current kernels.
- No source checked for CodSpeed pricing, GitHub integration details, or walltime-runner availability for open-source projects.
- `tracing-chrome` and Perfetto export crates were not researched. Their mention above is a suggestion, not verified.

---

## 5. Fuzzing, property tests, unsafe/FFI checking, and supply-chain/license gates (including ML model licenses)

### Takeaway
Use proptest for pipeline invariants and cargo-fuzz (libFuzzer) for parsers and IPC (config files, IPC messages, MT API JSON responses, image decoders). Run Miri only on pure-Rust `unsafe` code, since Miri cannot execute most FFI. Run AddressSanitizer on Linux/macOS targets for FFI-heavy integration tests (capture, ONNX Runtime). Gate dependencies with cargo-deny (licenses, advisories, bans, sources) and generate attribution with cargo-about. Model weights need a separate, manually curated license ledger, because cargo tooling does not see them (e.g. xCOMET is NC-licensed).

### Cited Findings
- cargo-fuzz is "the recommended tool for fuzz testing Rust code". It wraps libFuzzer via libfuzzer-sys and supports Linux and macOS, with Windows-specific guidance available — [Rust Fuzz Book](https://rust-fuzz.github.io/book/cargo-fuzz.html)
- Miri has "no access to most platform-specific APIs or FFI". An experimental `-Zmiri-native-lib=<path>` exists, with warnings. Linux targets have the best support and Windows is "supported less well". Run it with `cargo miri test` on nightly — [Miri README](https://github.com/rust-lang/miri)
- Rust sanitizers (nightly `-Zsanitizer=`): address, hwaddress, leak, memory, thread, realtime, cfi, etc. AddressSanitizer targets include `aarch64-apple-darwin`, `x86_64-apple-darwin`, `aarch64-unknown-linux-gnu` and `x86_64-unknown-linux-gnu`. Windows MSVC is not listed. Usage: `RUSTFLAGS=-Zsanitizer=address cargo build -Zbuild-std --target ...` — [Unstable book: sanitizer](https://doc.rust-lang.org/beta/unstable-book/compiler-flags/sanitizer.html)
- cargo-deny checks licenses (allow list, exceptions, confidence threshold, clarify, private crates; SPDX evaluation), advisories, bans and sources. Its caveat: it "doesn't exhaustively search source code" — [cargo-deny licenses](https://embarkstudios.github.io/cargo-deny/checks/licenses/index.html)
- cargo-about generates third-party license listings via Handlebars templates (`cargo about init`, `cargo about generate about.hbs > license.html`) — [cargo-about](https://github.com/EmbarkStudios/cargo-about)
- Model license examples: XCOMET-XL is CC-BY-NC-SA-4.0 and gated — [HF](https://huggingface.co/Unbabel/XCOMET-XL). MetricX-24 is Apache-2.0 — [metricx](https://github.com/google-research/metricx). meikiocr models are "freely available under permissive licenses" — [meikiocr](https://github.com/rtr46/meikiocr)

### Inferences
- **Fuzz targets**:
  - IPC/debug protocol decoder
  - settings/TOML/JSON import
  - hotkey string parser
  - MT provider response parsers (truncated, invalid UTF-8, huge payloads)
  - OCR result post-processor (arbitrary boxes and strings)
  - any custom image-format or shared-memory frame header parsing (PipeWire SPA buffers, WGC frame metadata)
  
  Run them on Linux CI nightly with a time budget, and keep the corpora in-repo.
- **proptest properties**:
  - Overlay layout never exceeds the screen bounds or the region rect.
  - Translation-cache key stability under whitespace and NFKC variants.
  - Region-diff idempotence.
  - Hotkey round-trip parse/format.
- Put all `unsafe` FFI behind small modules (capture backends, ONNX Runtime bindings). Run Miri on the pure-Rust parts (ring buffers, frame-pool lifetimes). Run ASan nightly on Linux x86_64 and macOS arm64 for integration tests that exercise capture and inference FFI.
- Run `cargo deny check` (licenses, advisories, bans, sources) on every PR, and `cargo about generate` at release to ship THIRD_PARTY_NOTICES.
- Maintain `models.toml` listing each model's ID, revision hash, sha256, license SPDX, commercial-use flag and attribution text. Add a CI check that fails if a shipped or default-downloadable model is not in the allowlist, or has an NC license in a commercial build.

### Gaps
- cargo-audit vs cargo-deny overlap and cargo-vet were not researched (budget).
- I did not confirm whether the Rust ASan target list includes `x86_64-pc-windows-msvc` in the stable docs. It was absent from the beta unstable-book page.

---

## 6. Packaging, signing, distribution and auto-update per platform (Windows, macOS, Linux; Rust packaging and updater tools)

### Takeaway
- **Windows**: sign everything with Azure Artifact Signing (formerly Trusted Signing, GA; $9.99/mo; individuals only in US/Canada) or an OV certificate. EV no longer buys SmartScreen reputation. Ship an NSIS/MSI installer (cargo-packager) or a Velopack Setup.exe, and publish to winget and the Microsoft Store. Store registration is now free for individuals, and Store distribution avoids SmartScreen entirely.
- **macOS**: Developer ID plus hardened runtime plus notarytool (or rcodesign) plus staple, in a DMG. A Homebrew cask now requires signed and notarized builds. Update with Sparkle 2 or Velopack.
- **Linux**:
  - Flatpak/Flathub: build from source, minimal static permissions, portals mandatory where they exist. Layer-shell may be withheld from sandboxed clients via security-context.
  - AppImage: needs FUSE2 or extract-and-run, and needs appimage-run on NixOS.
  - Also .deb, a pacman/AUR package and a Nix flake.
- cargo-dist is CLI-oriented (no DMG, cask or Flatpak). cargo-packager covers GUI bundles. Velopack adds installers plus delta auto-updates for Windows, macOS and Linux (AppImage).

### Cited Findings
**Windows signing and reputation**
- Artifact Signing (formerly Trusted Signing) is a managed code-signing service:
  - Compliance level is FIPS 140-3 Level 3.
  - It does not support free, trial or sponsored Azure subscriptions.
  - It does not issue EV certificates ("no plan to issue EV certificates in the future").
  - Custom CN/O is not allowed.
  - Certificates are never handed to you; signing happens in the service.
  - It integrates via SignTool + dlib, PowerShell, GitHub Actions or the SDK.
  - The timestamp server is `http://timestamp.acs.microsoft.com`.
  - Resources cannot be migrated across subscriptions or tenants.
  
  Source: [Artifact Signing FAQ (updated 2026-10-06)](https://learn.microsoft.com/en-us/azure/artifact-signing/faq)
- Eligibility: Public Trust certificates are available to organizations in the US, Canada, EU, UK, Australia, NZ, Japan, South Korea, Singapore, Switzerland, Norway and Israel. Individual developers must be in the US or Canada — [Artifact Signing quickstart/FAQ (search excerpt)](https://learn.microsoft.com/azure/artifact-signing/quickstart)
- SmartScreen (MS Learn, updated 2026-08):
  - Reputation combines publisher (certificate) reputation and file-hash reputation.
  - "EV certificates no longer bypass SmartScreen… Paying a premium for EV solely to avoid SmartScreen warnings is no longer justified."
  - Store apps are re-signed by Microsoft and "never subject to SmartScreen download warnings".
  - Artifact Signing "starts at $9.99/month".
  - Reputation "can take several weeks and hundreds of clean installs".
  - On Windows 11, Smart App Control "will block execution of unsigned files unless the file has a positive reputation".
  
  Source: [SmartScreen reputation for Windows app developers](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation). Corroborated by [ToDesktop](https://www.todesktop.com/blog/posts/windows-apps-psa-ev-certs-do-not-grant-immediate-reputation-anymore).

**Windows distribution channels**
- Microsoft Store developer registration has been free for individuals since Sept 2025, in about 200 markets with no credit card. Win32 (MSI/EXE) apps are accepted — [Windows Developer Blog](https://blogs.windows.com/windowsdeveloper/2025/09/10/free-developer-registration-for-individual-developers-on-microsoft-store/)
- winget: submit a YAML manifest via PR to `microsoft/winget-pkgs`. Validate with `winget validate --manifest` and test with `winget install --manifest`. Authoring tools include wingetcreate, YamlCreate.ps1 and Komac. Supported installer formats are listed on the winget page (older docs say MSIX, MSI, APPX or .exe) — [MS Learn: Submit packages](https://learn.microsoft.com/en-us/windows/package-manager/package/)

**macOS signing and distribution**
- Notarization requirements:
  - Developer ID certificate (not Mac Distribution, ad hoc or development)
  - Hardened Runtime enabled
  - secure timestamp
  - no `com.apple.security.get-task-allow`
  - linked against the macOS 10.9+ SDK
  
  Submit via `notarytool` (altool and Xcode 13 uploads are rejected since 2023-11-01), and staple with `stapler`. Accepted forms include apps, UDIF disk images and flat installer packages. All Developer ID software must be notarized — [Apple: Notarizing macOS software](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution)
- macOS Sequoia removed the Control-click Gatekeeper bypass. Users must go to System Settings > Privacy & Security to run unsigned or unnotarized software (Apple, 2024-08-06) — [Apple Developer News](https://developer.apple.com/news/?id=saqachfa)
- rcodesign can notarize and staple without Xcode (`rcodesign notary-submit --wait --staple`), which enables signing from Linux CI — [rcodesign docs](https://gregoryszorc.com/docs/apple-codesign/main/apple_codesign_rcodesign_notarizing.html)
- Homebrew 5.0.0 changes:
  - Casks without codesigning and notarization are deprecated and "will be removed from the official tap by September 2026".
  - The `--no-quarantine` flag is deprecated.
  - Rationale cited: macOS Tahoe is the final Intel release, and arm64 code needs a valid signature.
  
  Source: [Workbrew: What Homebrew 5.0.0 means](https://workbrew.com/blog/what-homebrew-5-0-0-means-for-your-mac-fleet)
- Sparkle 2 uses EdDSA (`generate_keys` stores the private key in Keychain; `SUPublicEDKey` goes in Info.plist). `generate_appcast` builds appcasts and `.delta` updates. Sandboxed apps need extra XPC/launcher configuration. Release notes can be Markdown as of Sparkle 2.9 — [Sparkle documentation](https://sparkle-project.org/documentation/)
- macOS Sequoia screen-recording consent: apps using ScreenCaptureKit get a periodic prompt, monthly in the final design, saying the app "is requesting to bypass the system private window picker". Options are "Allow For One Month" or opening Settings, and there is no permanent grant. Apps can avoid the prompt via `SCContentSharingPicker`. A "Persistent Content Capture" entitlement exists but is undocumented — [9to5Mac](https://9to5mac.com/2024/08/14/macos-sequoia-screen-recording-prompt-monthly/); [Macworld](https://www.macworld.com/article/2429205/macos-sequoia-requires-regular-permission-checks-when-using-certain-apps.html)
- Mac App Store: a forum answer (non-Apple user, May 2023) says many App Store apps use ScreenCaptureKit — [Apple forum 728140](https://developer.apple.com/forums/thread/728140). A June 2025 developer question asks why the HotKey library works in a sandboxed app "when documentation says it shouldn't"; there was no DTS answer — [Apple forum 790771](https://developer.apple.com/forums/thread/790771)

**Linux distribution**
- Flathub requirements:
  - "Static permissions must be kept to an absolute minimum. Applications should rely on XDG Portals". Using an available portal is mandatory.
  - Everything must be built from source with no network during build, and prebuilt binaries are not allowed in PRs.
  - Upstream submitters do not need extra-data.
  - App IDs need verified domain control.
  - Licenses go to `$FLATPAK_DEST/share/licenses/$FLATPAK_ID`.
  - Shell, window-manager and DE extensions and tray-only apps are rejected.
  
  Source: [Flathub requirements](https://docs.flathub.org/docs/for-app-authors/requirements)
- Flatpak permission guidance: Wayland-capable apps should use `--socket=wayland` plus `--socket=fallback-x11`. Use `--device=dri` for GPU and avoid `--device=all` when possible. `--share=network` also exposes host abstract sockets. Use minimal `--talk-name` — [Flatpak sandbox permissions](https://docs.flatpak.org/en/latest/sandbox-permissions.html)
- Flatpak supports the Wayland security-context-v1 protocol, so compositors can identify sandboxed clients and restrict features — [Phoronix](https://Phoronix.com/news/Flatpak-Wayland-Security-Ctx); [wayland-protocols MR 68](https://gitlab.freedesktop.org/wayland/wayland-protocols/-/merge_requests/68). Example of a compositor withholding protocols from sandboxed clients: layer-shell, session lock, screen/output/window capture, virtual keyboard/pointer, and global window discovery — [Umbriel/Noctalia docs](https://docs.noctalia.dev/umbriel/security/)
- The GlobalShortcuts portal (introduced in xdg-desktop-portal 1.16; doc describes interface version 2) has methods `CreateSession`, `BindShortcuts` (with `preferred_trigger`), `ListShortcuts` and `ConfigureShortcuts` (v2), and signals `Activated`, `Deactivated` and `ShortcutsChanged` — [portal docs](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.GlobalShortcuts.html); [Flathub discourse: Portals 1.16](https://discourse.flathub.org/t/portals-1-16-0-release-is-out/3404)
- GlobalShortcuts behaviour per desktop:
  - KDE shows a UI to accept or change keys.
  - Hyprland ignores preferred triggers and needs `hyprctl globalshortcuts` binding.
  - wlr and cosmic portals did not support it as of the March 2024 source.
  
  Sources: [dec05eba blog (2024-03)](https://dec05eba.com/2024/03/29/wayland-global-hotkeys-shortcut-is-mostly-useless/). GNOME 48 reportedly implemented it — [Fedora discussion](https://discussion.fedoraproject.org/t/xdg-global-keybinds-portal-in-gnome/121019). The GNOME feature-request issue content seen did not show closure — [xdg-desktop-portal-gnome #85](https://gitlab.gnome.org/GNOME/xdg-desktop-portal-gnome/-/issues/85)
- AppImage needs FUSE. On newer Ubuntu/Debian (FUSE 3 default) users must `sudo apt install libfuse2`. The fallback is `--appimage-extract-and-run` or `APPIMAGE_EXTRACT_AND_RUN=1` — [AppImage docs: FUSE](https://docs.appimage.org/user-guide/troubleshooting/fuse.html)
- NixOS cannot run AppImages natively because of hardcoded library paths. Use `appimage-run` or `programs.appimage = { enable = true; binfmt = true; }` — [NixOS wiki: AppImage](https://wiki.nixos.org/wiki/Appimage)
- Decky Loader: a React/TS frontend runs in Steam's CEF and a Python backend runs as a root systemd service, communicating over JSON-RPC/WebSockets. The project was still active in 2026 (last push Apr 30, 2026, per aggregator) — [DeepWiki (AI-generated summary; treat with caution)](https://deepwiki.com/SteamDeckHomebrew/decky-loader); [awesome.ecosyste.ms](https://awesome.ecosyste.ms/projects/github.com%2Fsteamdeckhomebrew%2Fdecky-loader)

**Rust packaging and updater tools**
- cargo-dist installers: shell, PowerShell, npm, Homebrew formula and MSI. Unsupported or requested formats include Flatpak, macOS Cask/DMG and winget — [cargo-dist book: installers](https://axodotdev.github.io/cargo-dist/book/installers/index.html). It was still releasing in 2026 (0.31.0 Feb 2026; 0.32.0 May 2026 per package trackers) — [FreshPorts cargo-dist](https://freshports.org/devel/cargo-dist)
- cargo-packager formats:
  - macOS: .app and .dmg
  - Linux: .deb, AppImage, and pacman (.tar.gz + PKGBUILD)
  - Windows: NSIS .exe and WiX .msi
  
  Config lives in `Packager.toml`, `packager.json` or `[package.metadata.packager]`. A companion `cargo-packager-updater` crate exists — [cargo-packager](https://github.com/crabnebula-dev/cargo-packager); [CrabNebula docs](https://docs.crabnebula.dev/packager/)
- Velopack:
  - Cross-platform install and auto-update framework (written in Rust), with Rust, C#, JS, C++ and Python SDKs.
  - Rust integration: `VelopackApp::build().run()` plus `UpdateManager`; package with `vpk pack -u AppId -v 1.0.0 -p target/release -e app.exe`.
  - Outputs: Windows `Setup.exe`, `Portable.zip` and `.nupkg` full and delta packages; macOS a signed `.pkg` around the `.app`; Linux an `.AppImage` only ("does not create an installer").
  - Supports channels and ARM64.
  
  Sources: [Velopack Rust quickstart](https://docs.velopack.io/getting-started/rust); [Packaging overview](https://docs.velopack.io/packaging/overview); [Linux](https://docs.velopack.io/packaging/operating-systems/linux); [macOS](https://docs.velopack.io/packaging/operating-systems/macos)

### Inferences
- **Windows recommended pipeline**:
  - Build on `windows-2025` (x64) and `windows-11-arm` (ARM64).
  - Sign every PE file, including bundled `onnxruntime.dll`, DirectML and other DLLs, using Artifact Signing via its GitHub Action if the developer qualifies (US/Canada individual, or an organization in the listed countries). Otherwise use an OV certificate in a cloud HSM.
  - Package as Velopack `Setup.exe` (delta updates, per-user install with no UAC) or NSIS/MSI via cargo-packager.
  - Also submit the MSI/EXE to the Microsoft Store (free; avoids SmartScreen) and to winget (automate PRs with wingetcreate or Komac in the release workflow).
  - Expect SmartScreen warnings for weeks after the first signed releases and tell beta users. Test with Smart App Control enabled on a clean Windows 11 VM.
- **macOS recommended pipeline**:
  - Build universal or per-arch `.app`, sign with Developer ID plus hardened runtime and secure timestamp, notarize with `notarytool submit --wait` (or rcodesign from Linux), staple, wrap in a DMG, and sign and notarize the DMG too.
  - Publish a Homebrew cask in a custom tap, or homebrew/cask once notability allows.
  - Updates via Sparkle 2 (EdDSA appcast) or Velopack (one updater across all OSes).
  - Mac App Store: defer. The sandbox status of global hotkeys is unclear, and screen-capture consent semantics differ.
  - QA must exercise the monthly ScreenCaptureKit re-consent prompt (macOS 15+) and the `SCContentSharingPicker` path.
- **Linux recommended set**:
  1. Flathub Flatpak: portal ScreenCast plus GlobalShortcuts, wayland plus fallback-x11 sockets, `--device=dri`, network. Models are downloaded at runtime into the app's data dir; confirm with Flathub reviewers.
  2. AppImage via Velopack or cargo-packager, for self-updating users. Document the libfuse2 requirement.
  3. .deb (cargo-packager) and an AUR PKGBUILD. cargo-packager lists no .rpm, so use another tool for Fedora .rpm, or rely on Flatpak.
  4. A Nix flake with a NixOS module, for the developer's own platform.
  5. Immutable distros (Silverblue, Bazzite, SteamOS) get Flatpak first. SteamOS Game Mode integration (gamescope overlay atom) may require a non-Flatpak helper or a Decky plugin, because Decky backends run as root outside Flatpak.
- **Critical Flatpak risk**: compositors implementing security-context may refuse wlr-layer-shell, screencopy or virtual-input to Flatpak clients. The overlay must degrade gracefully (xdg-toplevel fallback) and the test matrix must include "Flatpak build on each compositor".
- **Updater choice**: Velopack gives one framework across Windows, macOS and Linux (AppImage) with delta updates. Distro packages (Flatpak, deb, AUR, Nix, winget, Store, Homebrew) must have self-update disabled at build time (feature flag) and be tested for that.

### Gaps
- Artifact Signing pricing tiers (signature quotas) and any 2026 expansion of individual eligibility beyond US/Canada were not confirmed beyond the FAQ, quickstart and SmartScreen page.
- Not verified:
  - the current winget-supported installer types list (portable/zip support)
  - MSIX-specific capability requirements for WGC borderless capture (`graphicsCaptureWithoutBorder`)
  - whether WGC needs any capability for unpackaged Win32 apps
- Snap/Snapcraft considerations (strict confinement vs. layer-shell or screencast) were not researched.
- Velopack code-signing integration details (signtool / Artifact Signing flags, macOS notarization flags) were not captured. The docs pages fetched did not include them.
- cargo-packager's signing and notarization support and its updater's signature scheme were not visible in the README fetched.

---

## 7. Large ML model distribution (bundled vs download-on-first-use, integrity, mirrors) and how to test it

### Takeaway
Download models on first use from Hugging Face, pinned to full commit hashes and verified by SHA-256 (HF LFS/Xet files are content-addressed by SHA-256). Keep a mirror fallback (your own CDN or GitHub Release assets) and an offline import path. Bundle only a tiny default OCR model if any. The Rust `hf-hub` crate (2026 API: `HFClient`) deliberately does not read env vars, so mirror and offline settings must be wired explicitly. Test resumability, corruption, offline, rate-limit and mirror-failover paths as first-class cases.

### Cited Findings
- `hf_hub_download` / `snapshot_download` accept `revision` as a branch, tag, PR ref or full commit hash ("must be the full-length hash"). Filters are `allow_patterns` and `ignore_patterns`. The cache is version-aware under `HF_HOME`. The CLI is `hf download` with a `--dry-run` that lists sizes — [HF Hub download guide](https://huggingface.co/docs/huggingface_hub/guides/download)
- Xet storage: `hf_xet` queries the Xet CAS "with the LFS SHA256 hash for this file", then downloads chunk ranges via presigned URLs. `hf_transfer` is deprecated in favour of `hf_xet` — [HF Hub download guide](https://huggingface.co/docs/huggingface_hub/guides/download)
- The Rust `hf-hub` crate offers async `HFClient` and blocking `HFClientSync`. `HFClient::new()` uses the public endpoint with a cache in `.cache/huggingface/hub` relative to CWD. It "does not read environment variables automatically" (configure via `HFClient::builder()`). Errors include `AuthRequired`, `RepoNotFound` and `RateLimited`. Apache-2.0 — [huggingface/hf-hub](https://github.com/huggingface/hf-hub)
- Flathub forbids network access during build and requires all sources to be declared — [Flathub requirements](https://docs.flathub.org/docs/for-app-authors/requirements)

### Inferences
- **Manifest-driven model store**: a `models.toml` lists `repo`, `revision` (full hash), file list, size, sha256, license and `min_app_version`. The downloader:
  1. resolves the primary URL (HF), then mirrors in order;
  2. streams to `*.partial` with HTTP Range resume;
  3. verifies sha256 before atomically renaming into `$XDG_DATA_HOME/<app>/models/<sha256>/` (or the macOS/Windows equivalents);
  4. never uses CWD-relative caches. Override the hf-hub default.
- **Tests (in CI, with a local HTTP fixture server and VCR-style cassettes)**:
  - fresh download
  - resume after a mid-file connection drop
  - corrupt byte, which must lead to rejection and re-download
  - wrong sha in the manifest, which must give a hard error
  - 429 rate-limit with backoff
  - primary down with mirror success
  - offline with no cache (clear UX message), and offline with cache
  - disk full
  - read-only data dir (immutable distros, Flatpak)
  - proxy env vars
  - concurrent app instances racing on the same download, which needs a lock file
  - upgrade that changes the model revision (old one garbage-collected only after the new one verifies)
- Run a weekly live "canary" job against real HF that resolves each pinned revision and checks sha256, to catch upstream deletions or gating changes. Gated models (like xCOMET) must never be runtime dependencies.
- For Flatpak, ship no models in the bundle (build-from-source rule). Download at runtime into the sandbox data dir and document the network permission.

### Gaps
- No source checked for HF bandwidth/rate-limit policies for anonymous app downloads at scale, or for official HF mirror programs. Search budget was exhausted.

---

## 8. Real-world manual / device-lab test matrix and release QA checklist (which configurations matter most)

### Takeaway
The highest-risk axes are:
1. Linux compositor protocol support. Mutter/GNOME lacks layer-shell, Hyprland, KWin and Sway support it at different versions, and Flatpak sandboxing may hide it.
2. Global-hotkey mechanism per platform. The Wayland GlobalShortcuts portal varies widely, and Hyprland needs manual binding.
3. Capture-consent UX (macOS monthly re-prompts, Wayland portal dialogs, WGC yellow border).
4. Gamescope/SteamOS Game Mode, where overlays work only via gamescope's overlay mechanisms.
5. DPI/HDR/multi-monitor.
6. Windows ARM64 and Smart App Control.

Prioritize a matrix that covers each protocol path once on real GPUs, rather than every distro.

### Cited Findings
- wlr-layer-shell support: Hyprland 0.52.1 (v5), KWin 6.7 (v5), Sway 1.11 (v4). Mutter is unsupported. 16 compositors are listed in total — [wayland.app](https://wayland.app/protocols/wlr-layer-shell-unstable-v1)
- GlobalShortcuts portal behaviour differs: KDE shows a binding UI; Hyprland ignores preferred triggers and needs `hyprctl globalshortcuts`; wlr and cosmic portals lacked support (as of 2024-03) — [dec05eba](https://dec05eba.com/2024/03/29/wayland-global-hotkeys-shortcut-is-mostly-useless/). GNOME 48 reportedly added it — [Fedora discussion](https://discussion.fedoraproject.org/t/xdg-global-keybinds-portal-in-gnome/121019)
- gamescope needs NVIDIA proprietary 515.43.04+ with `nvidia-drm.modeset=1`, Mesa 20.3+ for AMD, and Mesa 21.2+ for Intel — [gamescope README](https://github.com/ValveSoftware/gamescope)
- WGC shows a yellow border around captured items. HDR displays may deliver non-BGRA8 formats, giving washed-out captures if not handled — [MS Learn: Screen capture](https://learn.microsoft.com/en-us/windows/apps/develop/media-authoring-processing/screen-capture)
- `WDA_EXCLUDEFROMCAPTURE` requires Windows 10 2004+; older versions fall back to `WDA_MONITOR` behaviour — [SetWindowDisplayAffinity](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowdisplayaffinity)
- macOS 15+ ScreenCaptureKit apps get monthly re-consent prompts — [9to5Mac](https://9to5mac.com/2024/08/14/macos-sequoia-screen-recording-prompt-monthly/). Gatekeeper's Control-click bypass was removed in Sequoia — [Apple](https://developer.apple.com/news/?id=saqachfa)
- Smart App Control on Windows 11 blocks unsigned executables without positive reputation — [MS Learn SmartScreen](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation)
- macOS Tahoe (26) is the last macOS to support Intel Macs (per Homebrew's rationale) — [Workbrew](https://workbrew.com/blog/what-homebrew-5-0-0-means-for-your-mac-fleet)

### Inferences
**Proposed device-lab matrix (minimum viable, about 20 configurations).** P0 means every release candidate, P1 every minor release, P2 best-effort or community.

- **Windows**
  - P0: Win11 25H2 x64 with NVIDIA, 150% DPI, dual monitor of mixed DPI, HDR on.
  - P0: Win11 ARM64 (Snapdragon X) with Smart App Control on and a fresh SmartScreen state.
  - P1: Win11 x64 with Intel iGPU at 100%.
  - P1: Win10 22H2 x64 (check whether still in the support policy).
- **macOS**
  - P0: macOS 26 on Apple Silicon (Retina plus a non-Retina external display, Stage Manager on, full-screen Space).
  - P1: macOS 15 on Apple Silicon.
  - P1: macOS 26 on Intel (last Intel release).
- **Linux Wayland**
  - P0: KDE Plasma 6.x (KWin layer-shell v5) on AMD.
  - P0: GNOME 48+ (no layer-shell: fallback path plus GNOME GlobalShortcuts) on Intel.
  - P0: COSMIC on NVIDIA. This is the dev workstation, NixOS.
  - P1: Sway 1.11.
  - P1: Hyprland 0.52+ (manual hotkey binding).
  - P2: niri.
- **Linux X11**
  - P1: Xorg session (KDE X11 or Xfce) on NVIDIA proprietary.
  - P1: XWayland game under a Wayland session.
- **Gamescope**
  - P0: Steam Deck SteamOS Game Mode (overlay atom, controller-only hotkey/trigger, battery test).
  - P0: Steam Deck Desktop Mode (KDE) with the Flatpak.
  - P1: Bazzite Game Mode on a non-Deck handheld (ROG Ally / Legion Go).
  - P1: Playtron OS.
- **Packaging variants per Linux config**: Flatpak (P0), AppImage (P1), native .deb/AUR/Nix (P1/P2). Run the Flatpak on each compositor to catch security-context protocol restrictions.
- **Immutable distros**: Fedora Silverblue (Flatpak), Bazzite (Flatpak plus Game Mode), SteamOS (read-only root: Flatpak and Decky), NixOS (flake and appimage-run).

**Content/app matrix** (each with expected OCR difficulty):
- **VN engines**: KiriKiri/KAG (Windows, often under Wine/Proton on Linux), Ren'Py (native on all three OSes), Unity VNs, TyranoBuilder (Electron/NW.js), RPG Maker MV/MZ (NW.js) and VX Ace (RGSS), plus a Wine/Proton-run Windows VN on Linux/gamescope. Run exclusive-fullscreen vs borderless vs windowed on Windows.
- **E-readers**: Kindle for PC/Mac, Kobo desktop, calibre viewer, web readers in Chrome/Firefox/Safari. Watch for DRM'd or protected windows returning black frames.
- **Manga readers**: browser-based viewers, Komga/Kavita web, local CBZ viewers. Vertical text and furigana.
- **Browsers**: with hardware acceleration on and off, and DRM video, which typically captures as black.

**Release QA checklist** (per platform, scripted where possible):
1. Install from each channel on a clean VM: signature valid (`signtool verify /pa`; `spctl -a -vv` and `stapler validate`; `flatpak info`), with no SmartScreen or Gatekeeper hard block (expected "unrecognized" warnings documented).
2. First-run permissions: macOS Screen Recording prompt, the monthly re-prompt path (simulated by resetting with `tccutil reset ScreenCapture <bundle>`), Wayland portal ScreenCast dialog plus restore-token persistence across restarts, GlobalShortcuts binding dialog (KDE/GNOME) and the Hyprland manual-binding docs.
3. Model download: fresh, resume, offline, mirror failover, and the license notice shown.
4. Overlay behaviour: always-on-top over a full-screen VN, click-through, moving and resizing in "edit mode", multi-monitor move, DPI change while running, display hot-unplug, sleep/resume.
5. Capture exclusion: no self-OCR feedback loop. Overlay invisible in OBS/Discord screen share where the OS supports exclusion; document platforms where it is not.
6. Hotkeys: register, conflict detection, rebinding; works while a game has focus; works in gamescope Game Mode via controller chord.
7. Latency smoke: E2E p50/p95 on reference hardware within budget. Idle CPU and power within budget on Steam Deck battery.
8. Update flow: Velopack/Sparkle update from N-1 to N (delta); a rollback/failed-update leaves the app runnable; distro-packaged builds do not self-update.
9. Uninstall leaves no orphaned autostart entries and optionally removes models.
10. Accessibility/i18n: UI scaling, a high-contrast theme, CJK font fallback present on minimal installs (Flatpak runtime fonts, NixOS).

### Gaps
- Not researched:
  - concrete VN engine rendering quirks (e.g. whether KiriKiri or Unity titles in exclusive fullscreen block WGC)
  - which e-reader apps set display affinity or protected content (Kindle for PC is a suspect but unverified)
  - gamescope Game Mode overlay specifics (atoms and focus rules) beyond the OpenGamepadUI API names
- No authoritative data found on market share of Linux compositors or GPUs among VN players to weight the matrix. The priorities above are judgment calls.
- Windows 10 support status for the target audience in 2026 was not verified.
- COSMIC's current GlobalShortcuts portal and layer-shell-for-sandboxed-clients status could not be verified. The search budget ran out, and the only source is from 2024.
