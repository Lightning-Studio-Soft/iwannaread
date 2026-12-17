# Translate every screen from one Rust core

> **Phase 0 update (2026-10-08).** The spikes tested this design and corrected parts of it: meikiocr's weights are LGPL-3.0; PP-OCRv6 tiny's recogniser cannot read Japanese; Flatpak loses layer-shell and capture on COSMIC, sway and niri; the iced fork needed a fix to build for Windows and macOS. See [`docs/spikes/README.md`](../docs/spikes/README.md) for every verdict and correction, and `ROADMAP.md` for current status.

Build a Rust workspace with a UI-agnostic core that captures, gates on change, runs OCR, translates with context and keeps a translation memory. That core drives one iced overlay through **iced_layershell on every platform**, from the playtron-os fork stack you maintain. The fork gains a platform-neutral surface API and one native event-loop backend per platform. The existing Wayland backend serves every compositor that supports layer-shell: KWin, COSMIC, the wlroots family, Hyprland and niri. A new X11 backend covers X11 sessions and GNOME, which needs XWayland because Mutter rejected layer-shell ([wayland.app](https://wayland.app/protocols/wlr-layer-shell-unstable-v1), [mutter#973](https://gitlab.gnome.org/GNOME/mutter/-/issues/973)). Win32 and AppKit backends follow, so winit is not needed for the overlay anywhere. The one decision that makes "sit right on the visual novel's dialogue box" work everywhere is to **capture the game's own window, not the screen**. Window capture keeps the overlay out of OCR on every platform, and OS-level exclusion plus pixel masking cover the cases where it is unavailable. The defaults are bundled Apache-2.0 ONNX OCR (PP-OCRv6 plus meikiocr on ONNX Runtime, with Apple Vision on Mac) and a bring-your-own-key **Claude Haiku 5.5** translator, which costs roughly $0.04–0.09 per reading hour. Around that sit DeepL's free `context` parameter, a bundled MPL-2.0 Bergamot fallback, and downloadable local LLMs whose licences CI checks. The translation box has exactly two interaction states, click-through *Reading* and grabbable *Arrange*. It snaps magnetically into place and has a Cover mode that locks onto the captured dialogue region, and it never takes focus. Nobody occupies this position today. LunaTranslator, UGTLive and Translumo are Windows-only, Linux tools translate one screenshot at a time, and Sugoi Lens's Linux support is closed and undocumented. The biggest risks are plumbing, not translation quality: your fork's untested Windows and macOS paths and the new backends there, GNOME, and Flatpak sandbox restrictions. The roadmap ships Linux first, then Windows, then macOS, and validation spikes retire each platform's risks before its feature work begins.

## Nobody ships continuous translation on Wayland or Mac

The incumbents are strong but platform-locked. **LunaTranslator** is the feature leader: about 13.6k stars, GPL-3.0, releases every few days in October 2026, with hooking, OCR, LLM context, glossaries and an in-box overlay. It supports only Windows 10/11, and its Wine/Wayland bugs were closed "not planned" ([README](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/README.md), [#909](https://github.com/HIllya51/LunaTranslator/issues/909)). Translumo is a WPF/.NET 8 app ([csproj](https://github.com/ramjke/Translumo/blob/master/src/Translumo/Translumo.csproj)). UGTLive needs **Windows plus an NVIDIA RTX 20–50 GPU with 8 GB of VRAM** ([UGTLive](https://github.com/SethRobinson/UGTLive)). GameSentenceMiner says its overlay "is not functional on Linux" ([GSM docs](https://docs.gamesentenceminer.com/docs/getting-started/linux)), and meikipop's popups work only over XWayland windows ([meikipop #94](https://github.com/rtr46/meikipop/issues/94)). Sugoi Lens V3 advertises Linux support but publishes no capture or OCR details, and it ships to Patreon first ([Sugoi blog](https://blog.sugoitoolkit.com/sugoi-lens-v3/)). A Linux forum reply sums it up: "You will be very hard-pressed to find something… that does more than just a single image at a time" ([Garuda forum](https://forum.garudalinux.org/t/is-there-a-google-lens-live-translation-of-text-program-for-desktop/36145)).

What users complain about is **plumbing, not translation**. The recurring issues are:

- antivirus quarantining injected hook DLLs ([LunaTranslator docs](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/README.md));
- overlays that cannot appear over exclusive fullscreen;
- fragile Python/CUDA installs;
- Wayland focus stealing and dead hotkeys ([owocr #38](https://github.com/AuroraWright/owocr/issues/38));
- scraped free translation endpoints that break.

Translumo's 1.1.0 notes report that in 2026 "All three translators broke… Google moved its endpoint… DeepL went behind Cloudflare. Yandex now shows a captcha" ([Translumo v1.1.0](https://github.com/ramjke/Translumo/releases/tag/v.1.1.0)). Translation quality, meanwhile, is largely solved by LLMs. On the VNTL visual-novel benchmark GPT-4o scores **0.75** against Google Translate's **0.54** ([VNTL leaderboard](https://huggingface.co/datasets/lmg-anon/vntl-leaderboard)). The product opportunity is therefore reliability, polish and reach.

The field has already worked out the hard algorithms, and you should reimplement them rather than port them:

- **owocr:** diffs OCR *lines* rather than pixels, recovers lines lost during typewriter animation, filters furigana smaller than 0.85× the kanji line, and sends only changed crops to a slower, more accurate engine ([owocr run.py](https://github.com/AuroraWright/owocr/blob/master/owocr/run.py)).
- **Translumo:** polls adaptively (115/320/620 ms) and keeps a fuzzy Jaro+Dice cache ([TranslationProcessingService.cs](https://github.com/ramjke/Translumo/blob/master/src/Translumo.Processing/TranslationProcessingService.cs)).
- **UGTLive:** waits 0.15 s for text to settle, with a 1.0 s cap ([ConfigManager.cs](https://github.com/SethRobinson/UGTLive/blob/main/src/ConfigManager.cs)).
- **LunaTranslator:** injects glossary entries only when they match the current line and fills character names from VNDB ([transoptimi.md](https://github.com/HIllya51/LunaTranslator/blob/main/docs/en/transoptimi.md)).
- **OverlayTrans:** tags requests with monotonic generation IDs so stale replies are discarded ([OverlayTrans](https://github.com/KaiyuanGONG/OverlayTrans)).

Most of that ecosystem is GPL-3.0: LunaTranslator, owocr, GSM, meikipop, mokuro and Yomitan. If you want a permissive licence that others can embed, you can study the behaviour of these tools and talk to their WebSocket and HTTP interfaces, but you cannot paste their code.

## One Rust core drives one iced_layershell overlay and three native helpers

### The workspace separates the pipeline from presentation

| Crate | Responsibility | Key dependencies |
|---|---|---|
| `core` | Pipeline orchestration on its own tokio runtime, event bus, per-game profiles, settings, SQLite translation memory | tokio, rusqlite |
| `capture` | `CaptureSource` trait: start(target = window, monitor or region; fps) → frames with damage and timestamp; one backend per OS path | windows-capture, screencapturekit, ashpd + pipewire, libwayshot, x11rb |
| `vision` | Change gate, `OcrEngine` trait, fusion (reading order, furigana filter, dedup) | ort, oar-ocr models, meikiocr ONNX |
| `translate` | `Translator::translate_stream(segment, ctx) → Stream<Delta>`, context engine, glossary, cost meter | reqwest + SSE, llama-cpp-2, ct2rs |
| `bus` | WebSocket in (Textractor port 6677, Luna `/api/ws/text/origin`), WebSocket/HTTP out, test-only debug IPC, CLI control verbs | tokio-tungstenite |
| `ui` | iced `view`/`update` for overlay and settings, theme and widgets, shared by every backend | playtron-os/iced |
| `shell` | iced_layershell daemon on every platform: the overlay surface and the settings window through the fork's platform-neutral surface API, input regions, blur requests | playtron-os/exwlshelleventloop: `layershellev` plus new X11, Win32 and AppKit event-loop crates |

Keep `core`, `capture`, `vision` and `translate` free of UI dependencies, so the same binary can run headless as `translator --daemon`. Headless mode lets the WebSocket API, the CLI verbs and the end-to-end test harness drive the pipeline without the overlay. Run everything in one process. OCR shares GPU textures with capture, and the latency budget has no room for IPC hops. The one exception is in-process llama.cpp: put it behind a feature flag and optionally in a child process, so a GPU-driver crash in local inference cannot take the overlay down.

The `bus` crate pulls in the existing hook ecosystem for free. Textractor's WebSocket extensions publish on port 6677 ([textractor_websocket](https://github.com/kuroahna/textractor_websocket)) and LunaTranslator serves `/api/ws/text/origin` ([apiservice.md](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/apiservice.md)). Consuming them gives you hooked text from Windows, and from Wine/Proton prefixes on Linux, without shipping a DLL injector, which is the main antivirus problem.

### Runtime detection picks the backend at startup

| Detected environment | iced_layershell backend |
|---|---|
| `WAYLAND_DISPLAY` with `zwlr_layer_shell_v1` in the registry (KWin, COSMIC, wlroots, Hyprland, niri) | Wayland (`layershellev`) |
| Wayland without layer-shell (GNOME, Weston) | X11, so the overlay runs as an XWayland client |
| X11 session | X11 |
| Windows | Win32 |
| macOS | AppKit |

The GNOME fallback works because Mutter's own code puts `_NET_WM_STATE_ABOVE` windows in `META_LAYER_TOP`, above the normal layer where fullscreen apps live. Mutter also honours X Shape input regions for click-through ([mutter window.c](https://gitlab.gnome.org/GNOME/mutter/-/blob/main/src/core/window.c), [window-x11.c](https://gitlab.gnome.org/GNOME/mutter/-/blob/main/src/x11/window-x11.c)). No pure-Wayland route exists on GNOME, because `xdg_toplevel` cannot ask to stay on top. Winit's Wayland `set_window_level` is literally a no-op ([winit-wayland common.rs](https://github.com/rust-windowing/winit/blob/master/winit-wayland/src/window/common.rs)).

### A platform-neutral surface API turns your fork into a cross-platform overlay toolkit

Your fork stack already covers almost everything an overlay needs on Wayland:

- the `overlay` layer;
- empty or arbitrary input regions through `SetInputRegion`;
- keyboard interactivity that can change at runtime;
- one surface per output, with the output layout exposed for moves across monitors;
- fractional scaling;
- blur, shadow and corner-radius requests over `org_kde_kwin_blur` and `ext_background_effect_v1` ([actions.rs](https://github.com/playtron-os/exwlshelleventloop/blob/master/iced_layershell/src/actions.rs), [commit e043757](https://github.com/playtron-os/exwlshelleventloop/commit/e043757), [commit 2a0797f](https://github.com/playtron-os/exwlshelleventloop/commit/2a0797f)).

Its risk lies on the other platforms. The fork is **293 commits ahead of and 556 behind** upstream iced, and its CI runs only format and lint on Ubuntu ([compare](https://github.com/iced-rs/iced/compare/master...playtron-os:iced:master), [workflows](https://github.com/playtron-os/iced/tree/master/.github/workflows)). Nobody is checking whether Windows and macOS builds even compile.

The design extends iced_layershell itself instead of adding a second windowing layer. iced_layershell gains a platform-neutral surface API with two surface kinds:

- an **overlay surface**, described by anchor, margins, layer, keyboard interactivity, input region and output, which is the model the Wayland backend already implements;
- a **normal window**, for settings.

Per-platform event-loop crates sit beside `layershellev` and implement that API, in this order:

1. **Wayland:** `layershellev`, which exists.
2. **X11:** covers X11 sessions and GNOME through XWayland. It is the first non-Wayland backend, so it proves the abstraction before Windows and macOS depend on it.
3. **Win32.**
4. **AppKit.**

Winit is then no longer needed for the overlay on any platform. Three fork changes remain:

1. **Missing layer-shell must not panic.** `layershellev` binds `zwlr_layer_shell_v1` with `.unwrap()`, so it panics on Mutter instead of returning an error the app can fall back from ([layershellev lib.rs](https://github.com/playtron-os/exwlshelleventloop/blob/master/layershellev/src/lib.rs)).
2. **Request a DirectComposition swapchain in iced_wgpu on Windows when the window is transparent.** wgpu's default DX12 swapchain `DxgiFromHwnd` "does not support transparency", only `DxgiFromVisual` does, and iced never selects it ([wgpu-types backend.rs](https://github.com/gfx-rs/wgpu/blob/trunk/wgpu-types/src/backend.rs), [iced compositor.rs](https://github.com/iced-rs/iced/blob/master/wgpu/src/window/compositor.rs)).
3. **Add Windows and macOS build and test jobs to the fork's CI.**

The winit patches an iced-on-winit overlay would have needed are dropped: a Win32 no-activate flag, the NSPanel backport, and the X11 hit-test fix that landed in winit 0.30.13 after your branch's 0.30.12 base ([winit changelog v0.30](https://github.com/rust-windowing/winit/blob/master/winit/src/changelog/v0.30.md), [playtron-os/iced Cargo.toml](https://github.com/playtron-os/iced/blob/master/Cargo.toml)).

Pin `iced`, `winit`, `wgpu`, `cosmic-text`, `cryoglyph` and `exwlshelleventloop` to one set of git revisions. Mixing them with crates.io iced 0.14 or pop-os's libcosmic iced will not compile into one binary.

### Native backends beat patched winit on Windows and macOS

Every overlay behaviour that matters on these platforms is a window-level property reachable from Rust, not a widget feature:

- **Windows:** `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST`, `WM_MOUSEACTIVATE` answered with `MA_NOACTIVATE`, click-through by toggling `WS_EX_TRANSPARENT | WS_EX_LAYERED`, and `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)`.
- **macOS:** the accessory activation policy, an `NSPanel` with `.nonactivatingPanel`, the `.screenSaver` level, and collection behaviour `[.canJoinAllSpaces, .canJoinAllApplications, .fullScreenAuxiliary, .stationary]`. That is Apple's DTS recipe, covered under macOS capture below.

Stock winit 0.30 fights several of these properties. On Windows, winit adds `WS_EX_NOACTIVATE` only to popup windows ([winit-win32 window_state.rs](https://github.com/rust-windowing/winit/blob/master/winit-win32/src/window_state.rs)). Its `WindowFlags::apply_diff` recomputes the full style set from winit's own flags and rewrites `GWL_EXSTYLE` with `SetWindowLongW` on every flag change, including the click-through toggle, visibility and always-on-top. Any `WS_EX_NOACTIVATE` or `WS_EX_TOOLWINDOW` the app sets on the raw `HWND` is therefore wiped whenever Reading and Arrange swap. `set_visible(true)` also uses `SW_SHOW` on every show after the first, and `SW_SHOW` activates the window ([winit v0.30.12 window_state.rs](https://github.com/rust-windowing/winit/blob/v0.30.12/src/platform_impl/windows/window_state.rs)).

On macOS, a real `NSPanel` must exist from creation, because runtime tricks are unreliable. Electron's `panel` type adds the non-activating mask to an `NSWindow` at runtime, and Electron users report that it still steals focus on newer macOS ([electron#35815](https://github.com/electron/electron/issues/35815), [Electron panel commit](https://ayakael.net/mirrors/electron/commit/21ef8501e7c71cd8d56828e21d310d07f9d86510)). Apple documents `NSNonactivatingPanelMask` as valid only for `NSPanel` ([Apple docs](https://developer.apple.com/documentation/appkit/nsnonactivatingpanelmask)). Winit PR #4035, "Implement ability to make non-activating window on macOS", merged on 2024-12-12 into the line that became 0.31 ([winit v0.31 changelog](https://github.com/rust-windowing/winit/blob/master/winit/src/changelog/v0.31.md)). It adds `with_panel` by declaring a `WinitPanel` NSPanel subclass with the same `declare_class!` macro the 0.30 branch uses. At about 78 added and 35 removed lines across six files, it would backport cleanly to the 0.30.12 fork ([winit#4035](https://github.com/rust-windowing/winit/pull/4035)). Two problems remain even with it:

- `set_visible(true)` calls `makeKeyAndOrderFront`, and `WinitPanel` returns true from `canBecomeKeyWindow`. A re-shown overlay therefore becomes the key window and receives the game's keystrokes ([winit v0.30.12 window_delegate.rs](https://github.com/rust-windowing/winit/blob/v0.30.12/src/platform_impl/macos/window_delegate.rs), [winit#4035](https://github.com/rust-windowing/winit/pull/4035)).
- `WindowLevel::AlwaysOnTop` maps to `kCGFloatingWindowLevel`, which the Apple DTS answer says is not enough over fullscreen apps ([Apple Forums 826308](https://developer.apple.com/forums/thread/826308)). `.screenSaver` must be set through the raw handle, and any later `set_window_level` call resets it.

Two designs were weighed against these facts. Both render through iced_wgpu, so their performance is the same, and both need the DirectComposition patch.

- **Rejected: iced on winit plus fork patches.** It needs a Win32 no-activate flag in `to_window_styles` with `SW_SHOWNOACTIVATE` on show, and a backport of PR #4035's `with_panel` plumbed through iced's macOS `PlatformSpecific` window settings. App-side glue would cover the rest: a `SetWindowSubclass` hook returning `MA_NOACTIVATE` from `WM_MOUSEACTIVATE`, winit 0.30's existing `with_no_redirection_bitmap` and `with_activation_policy(Accessory)`, and the `.screenSaver` level and collection behaviour on the raw `NSWindow`. The app would also have to show and level the panel through the raw handle rather than winit's `set_visible` and `set_window_level`. Every fix works against winit's own window state and adds to the fork's drift.
- **Chosen: native overlay backends.** The Win32 and AppKit backends inside iced_layershell own the window state, so nothing rewrites styles or makes the panel key behind the app's back. They also own the view and visual tree, which makes native backdrops practical: `NSVisualEffectView`, macOS 26 glass and Windows composition backdrops. The costs are the jobs winit does today, which each backend must now do itself: input translation, DPI and monitor changes, and redraw scheduling.

Other routes lose outright:

- **Full native UIs in SwiftUI and WinUI** mean three UIs and three test suites for a custom-drawn box, while the native parts that matter are already reachable from Rust.
- **Qt via cxx-qt** has the best out-of-the-box window flags, but brings C++, QML and LGPL, and discards the iced fork.
- **Tauri** has WebKitGTK/NVIDIA problems on Linux, reaches NSPanel only through a runtime class-swap plugin ([tauri-nspanel](https://github.com/ahkohd/tauri-nspanel)), and adds a second rendering stack.
- **Slint and egui** have no layer-shell, so the project would need two toolkits.

One limit no toolkit removes: nothing but an injected, in-process overlay can draw over true exclusive fullscreen on Windows, so the app recommends borderless instead (see the unsupported cases below). The larger risk is not the window code but the fork stack's untested Windows and macOS builds. The fork's CI only lints, and the wgpu fork's renderer changes affect every platform. Throwaway Win32 and AppKit prototypes test the surface API before it is frozen (spike S6), and spikes S7 and S8 open the Windows and macOS phases.

### Three native helpers cover what iced cannot

1. **A Swift static library on macOS**, exposed over a C ABI. It wraps VisionKit Live Text and Vision `RecognizeTextRequest`, the `TranslationSession` API, and an `NSGlassEffectView` (macOS 26) or `NSVisualEffectView` behind the Metal layer for real vibrancy. No Rust toolkit provides these, and `RecognizeTextRequest` is Swift-only ([Apple NSGlassEffectView](https://developer.apple.com/documentation/appkit/nsglasseffectview)).
2. **An optional GNOME Shell extension**, for users who want blur and guaranteed top-most, focus-free rendering on GNOME. Third-party developers report that "Only Shell extensions achieve non-windowed, truly topmost, non-focus-stealing, freely-positioned rendering" there ([voice-input#36](https://github.com/zhuxixi/voice-input/issues/36), a secondary source).
3. **A separately signed and distributed hook helper**, for later phases. It runs natively on Windows and inside the game's Proton prefix on Linux, and it stays separate so that the default install never trips antivirus.

Two cases stay deliberately unsupported:

- **True exclusive fullscreen on Windows.** "Windows does not allow other windows to draw on top of a game running in exclusive fullscreen" ([TH.GL FAQ](https://www.th.gl/faq/overlay-not-visible-fullscreen)), but Fullscreen Optimizations already runs most "exclusive" games borderless behind the scenes ([DirectX blog](https://devblogs.microsoft.com/directx/demystifying-full-screen-optimizations/)). Detect the case and tell the user to switch to borderless.
- **Vertical CJK rendering.** cosmic-text has no vertical writing mode ([cosmic-text](https://github.com/pop-os/cosmic-text)). It matters only for showing the vertical Japanese original in a learner view, so lay out vertical text per glyph on top of HarfRust later.

### Alternatives lose on Wayland overlays

- **egui** is quick to build with but immediate-mode and visually plainer. Keep it for a debug panel.
- **Slint** has no layer-shell and uses a GPLv3/royalty-free/commercial licence choice.
- **GPUI** has native layer-shell, but its published crate is 0.2.2 from October 2025.
- **Tauri** renders through WebKitGTK on Linux, where "most often NVIDIA GPUs… you get anything from a blank window to subtle rendering problems" ([Tauri docs](https://v2.tauri.app/develop/debug/linux-graphics/)). That is disqualifying for a gaming audience.
- **Qt via cxx-qt** has the best platform integration, but brings C++, QML and LGPL obligations.

iced, egui and Slint all share one real gap: neither upstream iced nor your fork has AccessKit ([iced #552](https://github.com/iced-rs/iced/issues/552)). The settings UI is invisible to screen readers until someone contributes it.

## Capture the game window, not the screen

Capturing only the game's own window solves three problems with one decision:

- the overlay is excluded from capture automatically, even when it sits exactly on the dialogue box;
- capture keeps working when other windows cover the game;
- OCR regions can be stored relative to the window, so they survive moves and resizes.

Every platform has such a path: WGC `CreateForWindow`, ScreenCaptureKit `desktopIndependentWindow`, portal `WINDOW` sources, ext-image-capture-source toplevels, and XComposite pixmaps. The default onboarding should therefore be "click the game window". A rectangle becomes a crop inside that window.

| Environment | Capture path | Overlay surface | Keeping overlay out of OCR | Global hotkeys |
|---|---|---|---|---|
| Windows 10 2004+ / 11 | WGC per window via `windows-capture` 2.0.1; monitor plus GPU crop for regions; DXGI duplication fallback | Win32 backend window, `WS_EX_TOPMOST/NOACTIVATE/TOOLWINDOW`, DirectComposition alpha, hit-test toggle | Window capture plus `WDA_EXCLUDEFROMCAPTURE` | `global-hotkey` 0.8 |
| macOS 14–26 | ScreenCaptureKit (`screencapturekit` 11.0.0), window or display plus `sourceRect` | AppKit backend `NSPanel`, `.nonactivatingPanel`, `.screenSaver` level, accessory policy | `SCContentFilter(excludingApplications:[self])` | `global-hotkey` 0.8 |
| X11 | XComposite window pixmap; XShm root crop (x11rb) | X11 backend ARGB window, `_NET_WM_STATE_ABOVE`, empty XShape input; override-redirect mode | Window capture, else masking | `global-hotkey` 0.8 |
| KDE Plasma 6 | Portal ScreenCast `WINDOW`, `persist_mode=2` | Layer shell, `overlay` layer | Window stream; `excludeFromCapture` on 6.6+ | Portal GlobalShortcuts |
| COSMIC | Portal (persists) or ext-image-copy-capture toplevel | Layer shell (v5) | Toplevel or window capture | None in portal; CLI verb bound in COSMIC settings |
| Sway, river, labwc | ext-image-copy-capture toplevel via libwayshot; portal fallback | Layer shell | Toplevel capture | CLI verb in compositor config |
| Hyprland, niri | Portal `WINDOW` stream (their screencopy is output-only) | Layer shell | Window stream; their exclusion rules paint black | Hyprland portal (manual bind); niri CLI |
| GNOME 48+ | Portal `WINDOW` stream (persists) | X11 backend under XWayland, with ABOVE and ShapeInput; optional Shell extension | Window stream, else masking | Portal GlobalShortcuts |

### Windows: WGC per window, DWM exclusion, borderless only

Windows.Graphics.Capture can create capture items for an `HWND` or monitor without the picker on Windows 10 1903 and later ([IGraphicsCaptureItemInterop](https://learn.microsoft.com/en-us/windows/win32/api/windows.graphics.capture.interop/nn-windows-graphics-capture-interop-igraphicscaptureiteminterop)). On 24H2, `MinUpdateInterval` and `DirtyRegions` throttle frames and report damage ([DirtyRegionMode](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.dirtyregionmode)).

The yellow capture border can only be removed on builds 20348 and later, which in practice means Windows 11. OBS shows the unpackaged-app recipe: `RequestAccessAsync(Borderless)`, then `IsBorderRequired(false)` ([IsBorderRequired](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.isborderrequired), [OBS winrt-capture.cpp](https://github.com/obsproject/obs-studio/blob/master/libobs-winrt/winrt-capture.cpp)). **Windows 10 users therefore always see the border** unless you fall back to Desktop Duplication, which has no border.

On HDR monitors, request `R16G16B16A16_FLOAT` and tone-map to SDR yourself, or captures look washed out ([MS Learn: Screen capture](https://learn.microsoft.com/en-us/windows/apps/develop/media-authoring-processing/screen-capture)). Set `WDA_EXCLUDEFROMCAPTURE` on every overlay window as belt and braces. It removes the window "everywhere else" while keeping it on the monitor ([SetWindowDisplayAffinity](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowdisplayaffinity)). Two things are not documented: whether it holds for `WS_EX_LAYERED | WS_EX_TRANSPARENT` windows, and whether DWM's multiplane overlays keep independent flip under a small topmost overlay. Both belong in spike S7. Use Per-Monitor V2 DPI awareness and resize to `WM_DPICHANGED`'s suggested rectangle when the box is dragged between monitors ([MS Learn High DPI](https://learn.microsoft.com/en-us/windows/win32/hidpi/high-dpi-desktop-application-development-on-windows)).

### macOS: ScreenCaptureKit filters replace sharingType

Apple's DTS-tested recipe for a panel that floats over another app's fullscreen Space on macOS 26 has five parts ([Apple Forums 826308](https://developer.apple.com/forums/thread/826308)):

- accessory activation policy;
- an `NSPanel` with `.nonactivatingPanel`;
- `hidesOnDeactivate = false`;
- `level = .screenSaver`;
- collection behaviour `[.canJoinAllSpaces, .canJoinAllApplications, .fullScreenAuxiliary, .stationary]`, then `orderFrontRegardless()`.

`ignoresMouseEvents` provides click-through. **Do not use `sharingType = .none` for exclusion.** Apple now calls it a "legacy constant that macOS no longer uses", and DTS says it only affects CGWindow-level capture ([SharingType.none](https://developer.apple.com/documentation/appkit/nswindow/sharingtype-swift.enum/none), [Forums 760234](https://developer.apple.com/forums/thread/760234)). Use `SCContentFilter(display:excludingApplications:[self] exceptingWindows:[])` instead. Every current and future overlay window is then removed from the composited frame, and the pixels underneath show through ([SCContentFilter](https://developer.apple.com/documentation/screencapturekit/sccontentfilter)).

Throttle with `minimumFrameInterval` and skip frames whose status is `.idle`. Remember that filters use points while buffers use pixels. Expect Sequoia's monthly "Allow For One Month" re-consent prompt for apps that bypass the system picker ([9to5Mac](https://9to5mac.com/2024/08/14/macos-sequoia-screen-recording-prompt-monthly/)). The `screencapturekit` crate (11.0.0, September 2026) exposes window exclusion and zero-copy IOSurface access to wgpu ([screencapturekit-rs](https://github.com/doom-fish/screencapturekit-rs)). Avoid `xcap` here: it still uses the legacy `CGWindowListCreateImage` ([xcap src/macos](https://github.com/nashaofu/xcap/tree/master/src/macos)).

### Linux desktops: portal windows, layer-shell overlays, patchy hotkeys

The xdg-desktop-portal ScreenCast API is the only universal Wayland path. Request `types = WINDOW|MONITOR` and `persist_mode = 2`, and **save the fresh `restore_token` returned by every `Start`**, because each token can be used only once ([portal ScreenCast docs](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html)). Persistence varies by backend:

- **KDE and COSMIC** implement persistence ([xdg-desktop-portal-cosmic screencast.rs](https://github.com/pop-os/xdg-desktop-portal-cosmic/blob/master/src/screencast.rs)).
- **xdg-desktop-portal-wlr** forces it off unless `XDPW_PERSIST_MODE` is set ([xdpw screencast.c](https://github.com/emersion/xdg-desktop-portal-wlr/blob/master/src/screencast/screencast.c)).

Some compositors offer a portal-free path. **Sway 1.11, river, labwc and COSMIC** support ext-image-copy-capture with foreign-toplevel sources. A native client can grab the game window there with no dialog and receive damage events ([wayland.app](https://wayland.app/protocols/ext-image-capture-source-v1)), and `libwayshot` 0.9 implements this ([libwayshot](https://github.com/waycrate/wayshot/blob/main/libwayshot/src/lib.rs)).

Exclusion rules differ by compositor:

- **KDE Plasma 6.6** can mark a window "invisible during screencast" through a window rule ([KWin MR 8442](https://invent.kde.org/plasma/kwin/-/merge_requests/8442)). Two things are untested: whether the content underneath shows through in monitor streams, and whether an ordinary app can set the flag programmatically.
- **niri's `block-out-from` and Hyprland's `noscreenshare`** draw **solid black rectangles**. That stops self-OCR but hides the text underneath, so it is useless for Cover mode ([niri wiki](https://github.com/YaLTeR/niri/wiki/Configuration:-Window-Rules)).

On X11, capture the game through XComposite. It is zero-copy with GL import and excludes the overlay, as OBS's `xcomposite-input.c` demonstrates ([OBS](https://github.com/obsproject/obs-studio/blob/master/plugins/linux-capture/xcomposite-input.c)). EWMH-compliant window managers stack *focused fullscreen* windows above ABOVE windows ([EWMH §9.10](https://specifications.freedesktop.org/wm/latest/ar01s09.html)), so offer an override-redirect mode that re-raises itself.

On layer-shell compositors the overlay is one full-output, transparent `overlay`-layer surface with exclusive zone −1. The panel is drawn inside it, and the input region is set to the panel rectangle only while arranging. Drags then happen client-side with no compositor round-trips. Damage tracking keeps the cost of blending a full-output buffer down.

Window capture has one Wayland-specific cost: by design, no client learns where another client's window sits on screen, and "Follow the game window" and "Cover the source text" both need that position. Fullscreen games are the easy case, because the window is the output. For windowed games the candidate sources, to be ranked by spike S5, are:

1. XWayland geometry, since Wine and Proton games are usually X11 clients;
2. compositor IPC: Sway's tree, Hyprland's client list, niri's IPC, KWin scripting, COSMIC's toplevel info;
3. locating the captured window frame inside a low-rate monitor frame.

Manual placement in Arrange is the floor. This gap was found after the research phase and is not yet backed by sources.

Global hotkeys follow a three-rung ladder:

1. `global-hotkey` on Windows, macOS and X11. It is "Linux (X11 Only)" ([global-hotkey](https://github.com/tauri-apps/global-hotkey)).
2. The portal GlobalShortcuts interface through `ashpd` where it exists: KDE, Hyprland and GNOME 48+ ([kde.portal](https://invent.kde.org/plasma/xdg-desktop-portal-kde/-/blob/master/data/kde.portal), [xdg-desktop-portal-gnome globalshortcuts.c](https://gitlab.gnome.org/GNOME/xdg-desktop-portal-gnome/-/blob/main/src/globalshortcuts.c)).
3. CLI verbs (`translator --toggle-lock`, `--capture`) for the user to bind on wlroots compositors, niri and **COSMIC, whose portal lists no GlobalShortcuts** ([cosmic.portal](https://github.com/pop-os/xdg-desktop-portal-cosmic/blob/master/data/cosmic.portal)).

### When exclusion fails, mask with the last clean pixels

Some cases have neither window capture nor OS exclusion: X11 root capture, Hyprland or niri monitor streams, and region mode on GNOME. In those cases the app masks its own overlay rectangles. Convert each rectangle into capture-buffer pixels, accounting for per-monitor scale, fractional scaling and the macOS bottom-left origin. Substitute the last clean pixels captured before the overlay appeared. Then answer "did the text under me change?" with three signals: damage intersecting the rectangle, a thin ring of pixels just outside it changing, or a deliberate one-frame hide when the user presses "re-read". Add a semantic guard as well: hash every string the overlay renders and discard any OCR result that matches one. That breaks feedback loops even when all other exclusion fails.

### A five-stage gate turns 60 fps into one OCR per line

1. **Gate on OS signals.** Use frame arrival and damage metadata: WGC `DirtyRegions`, SCK `dirtyRects` and `.idle`, PipeWire `SPA_META_VideoDamage` from KWin and xdpw, and ext-image-copy-capture damage ([KWin screencaststream.cpp](https://invent.kde.org/plasma/kwin/-/blob/master/src/plugins/screencast/screencaststream.cpp), [SCFrameStatus.idle](https://developer.apple.com/documentation/screencapturekit/scframestatus/idle)). Disable cursor capture everywhere.
2. **Diff a GPU thumbnail.** Downscale the region of interest on the GPU to a 64-pixel-wide grayscale thumbnail and compare it with the previous one using a hash or mean absolute difference. Games redraw every frame, so pixel diffing is mandatory for them.
3. **Settle.** Wait about 150 ms with a 1 s cap, and lengthen polling while text keeps growing (typewriter state), following UGTLive and Translumo.
4. **Run OCR.** Run detection first, recognise only changed boxes, then apply owocr-style line diffs with line recovery and a furigana filter.
5. **Deduplicate and translate.** Check fuzzy similarity against recent lines using Translumo's thresholds (0.65 for alphabetic scripts, 0.55 for CJK) ([TextResultCacheService.cs](https://github.com/ramjke/Translumo/blob/master/src/Translumo.Processing/TextProcessing/TextResultCacheService.cs)). Look the line up in the translation memory, then translate with generation-ID cancellation.

Also offer LunaTranslator's input-triggered mode, which captures 0.1 s after a click or Enter ([ocrparam.md](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/ocrparam.md)). For hooked text, ship LunaTranslator's repetition-filter presets, such as `AAABBB→AB` for shadow and outline redraws ([textprocess.md](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/textprocess.md)).

## Bundled ONNX OCR and Claude Haiku 5.5 set the defaults

### OCR: a tiered stack with clean licences

| Tier | Engine | Size | Licence | Role |
|---|---|---|---|---|
| Bundled default | PP-OCRv6 tiny or small (detection + recognition) | ~6.3 MB / ~30 MB | Apache-2.0 | Chinese, Japanese, English and 46 Latin-script languages |
| Bundled default | meikiocr detect + recognise | Small ONNX (exact size unpublished) | Apache-2.0 | Japanese game text ("comparable to OneOCR") |
| Bundled default | Korean PP-OCRv5 mobile recogniser | 14 MB | Apache-2.0 | Korean |
| Platform | Apple Live Text / Vision via Swift shim | OS | OS API | macOS default; reads vertical text from Sonoma on |
| Platform | WinRT `Windows.Media.Ocr` | OS | OS API | Zero-download fallback |
| Opt-in adapter | OneOCR (Snipping Tool), Chrome Screen AI | User's own install | Proprietary, never redistributed | Power users after legal review |
| Download | manga-ocr ONNX | ~441 MB | Apache-2.0 upstream; re-export licence unverified | Vertical text, manga bubbles |
| Cloud quality mode | Google Cloud Vision; VLM one-shot (Haiku 5.5, Gemini Flash-Lite) | — | Provider terms | Low confidence or stylised text |
| Excluded | Google Lens/Bing scraping, Surya weights, HunyuanOCR-1.5, Tesseract | — | ToS, revenue-gated, NC, quality | — |

Run every bundled model on `ort` 2.0.0-rc.13 (ONNX Runtime 1.28). It offers DirectML, CoreML, WebGPU over Vulkan or D3D12, OpenVINO, XNNPACK and MIGraphX, and falls back to CPU silently unless told to error ([crates.io ort](https://crates.io/api/v1/crates/ort), [ort EP docs](https://ort.pyke.io/perf/execution-providers)). `oar-ocr` 0.10 already packages PP-OCRv4–v6 pipelines in Rust and is the reference implementation to learn from ([oar-ocr](https://github.com/GreatV/oar-ocr)).

The latency budget fits on a CPU. On a Xeon, PP-OCRv5 *mobile* detection takes **28–58 ms** and mobile recognition **5–21 ms per line**. The 383 ms server detector is too slow for real time ([detection module](https://www.paddleocr.ai/latest/en/version3.x/module_usage/text_detection.html), [recognition module](https://www.paddleocr.ai/latest/en/version3.x/module_usage/text_recognition.html)). A one-to-four-line dialogue box should therefore OCR in under 150 ms on a laptop or APU.

Accuracy on stylised Japanese is the weak point. PaddleOCR's own server recogniser scores **0.737 on Japanese and 0.640 on artistic text**, against 0.90 on printed Chinese ([PP-OCRv5 docs](https://www.paddleocr.ai/latest/en/version3.x/algorithm/PP-OCRv5/PP-OCRv5.html)). The specialist engines, meikiocr for game text and manga-ocr for vertical bubbles, should lead for Japanese. The community consensus agrees: Live Text is best on Mac, OneOCR on Windows, meikiocr on Linux ([vnclub guide](https://vnclub.org/owocr-guide/)).

Platform engines have hard limits:

- **Windows AI `TextRecognizer`** runs **only on Copilot+ NPUs**, with no CPU or GPU fallback ([Windows AI APIs](https://learn.microsoft.com/en-us/windows/ai/apis/)).
- **OneOCR and Chrome Screen AI** carry no licence for third-party use ([PyPI oneocr](https://pypi.org/project/oneocr/), [Chromium screen_ai README](https://chromium.googlesource.com/chromium/src/+/main/services/screen_ai/README.md)). Load them only from the user's own install, and only after legal review.
- **Unofficial Google Lens** is "arguably the best OCR engine" ([owocr](https://github.com/AuroraWright/owocr)), but scraping it runs into Google's ban on automated access and reverse engineering ([Google ToS](https://policies.google.com/terms)).

Route vertical boxes, identified by aspect ratio or PP-OCR's orientation classifier, to manga-ocr or PP-OCR. When the fast engine's confidence is low, send only the changed crops to the quality tier, which is owocr's two-pass pattern.

Vision-LLM OCR is now cheap. Claude bills an image at ⌈w/28⌉×⌈h/28⌉ tokens ([Claude vision docs](https://platform.claude.com/docs/en/build-with-claude/vision)), so a 1000×300 dialogue crop is 396 tokens. At Haiku 5.5's $0.10/$0.50 per million tokens ([Haiku 5.5 overview](https://platform.claude.com/docs/en/models/haiku-5-5/overview)), one call that reads and translates a line costs about **$0.0001**, or about six cents per 500-line hour. That is my arithmetic from the published prices. Cost therefore no longer decides between VLM and local OCR. Latency, which nobody has measured, and box localisation decide instead. On the MangaOCR benchmark, GPT-4o, Gemini 2.5 Flash and Claude Sonnet 4.5 all scored **0%** end-to-end because they cannot return correctly localised boxes ([arXiv 2505.20298](https://arxiv.org/html/2505.20298v2)). Keep a local detector for geometry even in VLM mode.

### Translation: five tiers behind one streaming trait

| Tier | Backends | Cost (2026-10) | Licence / caveat |
|---|---|---|---|
| 0: bundled offline | Bergamot/Marian JA/ZH/KO→EN (C++ FFI) or OPUS-MT via ct2rs | Free | MPL-2.0 / Apache-2.0; weak on VN dialogue |
| 1: local LLM, downloaded | Desktop GPUs: Sugoi-14B-Ultra, Gemma 4, Qwen3.5-9B, via llama-cpp-2 with Vulkan | Free | Per-model: Gemma terms; Sugoi-14B Apache-2.0 |
| 2: bring-your-own-key MT | DeepL (free `context`, glossaries, `custom_instructions`), Azure (2M chars/month free), Google, Amazon | ≈$0.15–0.40/h after free tiers | Provider ToS |
| 3: bring-your-own-key LLM | **Claude Haiku 5.5** default; Claude Sonnet 5.5 premium; Gemini 3.1 Flash-Lite, GPT-5.4-nano/mini, DeepSeek Flash, any OpenAI-compatible URL (OpenRouter, Ollama, LM Studio) | Haiku 5.5 ≈$0.04–0.09/h; Sonnet 5.5 ≈$0.58/h | Provider ToS |
| Native | Apple `TranslationSession` (headless from macOS 26) | Free | OS API; nothing comparable on Windows or Linux |

The cost figures assume 500 lines per hour and come from the research team's model.

**Claude Haiku 5.5** (`claude-haiku-5-5`, released 2026-10-07) is the right default. It costs $0.10 input and $0.50 output per million tokens for prompts up to 100k, $0.01 per million for cache reads, has a **512-token cache minimum** compared with 4,096 on Haiku 4.5, and carries the "Fastest" latency label ([Haiku 5.5 overview](https://platform.claude.com/docs/en/models/haiku-5-5/overview), [pricing](https://platform.claude.com/docs/en/about-claude/pricing), [prompt caching](https://platform.claude.com/docs/en/build-with-claude/prompt-caching)). It has two quirks. Adaptive thinking is on by default and controlled by `effort`, so set it to `low`. Any non-default `temperature`, `top_p` or `top_k` returns a 400 error, so consistency must come from the prompt.

Sonnet 5.5 ($2/$10) is the "best quality" choice. Leave Opus 5.5 and Fable out of the live loop: Opus thinking cannot be disabled, which makes them a poor fit for sub-second display. Offer them for a "re-translate this scene carefully" action.

Classic MT is still worth wiring in. DeepL's `context` parameter "will not be counted toward billing" ([DeepL API](https://developers.deepl.com/docs/api-reference/translate)), so sending the previous 3–8 lines and the speaker gives stateless MT some discourse awareness for free. Azure's F0 tier covers about 133 reading hours a month ([Azure pricing](https://azure.microsoft.com/en-us/pricing/details/translator/)). Never default to scraped endpoints.

Some models must not ship with the app: NLLB (CC-BY-NC, "not released for production deployment"), SeamlessM4T and Sakura (NC-SA) ([NLLB card](https://huggingface.co/facebook/nllb-200-distilled-600M)). Let users point at their own files instead. For JA→EN quality on local hardware, Qwen3-30B-A3B scores 9.63 on JP-TL-Bench against GPT-4o's 9.12, while Qwen3-4B collapses to 4.10 ([JP-TL-Bench](https://arxiv.org/abs/2601.00223)). That makes a 30B MoE model the realistic offline quality ceiling on desktops with dedicated GPUs. Run local models through llama.cpp's Vulkan backend; mistral.rs lacks Vulkan ([mistral.rs](https://github.com/EricLBuehler/mistral.rs)).

On macOS 15 and later, `TranslationSession` translates fully on-device. Its headless `init(installedSource:target:)` arrives in macOS 26, and language packs must first be downloaded through a one-time SwiftUI `.translationTask` flow ([Apple](https://developer.apple.com/documentation/translation/translationsession/init(installedsource:target:))). Together with Vision OCR this gives Mac users a fully on-device default with no downloads. Windows lists "Live Translation" only as a future captions feature ([Windows AI APIs](https://learn.microsoft.com/en-us/windows/ai/apis/)).

### The context engine is an append-only, cache-friendly prompt

Evidence from manga translation research points one way. **Translating a page as a unit beats line-by-line**, with a BLEURT of 0.565 against 0.523. Feeding whole volumes hurts, while a rolling summary helps ([arXiv 2411.02589](https://arxiv.org/html/2411.02589v2)). Sugoi-14B's card says "context length around 10 lines [is] optimal" ([HF](https://huggingface.co/sugoitoolkit/Sugoi-14B-Ultra-GGUF)). The prompt therefore has four stacked blocks:

| Block | Contents | Caching |
|---|---|---|
| A | Static system prompt: localiser role, output contract, register rules, honorific policy toggle, and "input is OCR and may contain misrecognised kana" | Cached; about 600–1,200 tokens |
| B | Per-game glossary in `JP \| EN \| notes` form, seeded from VNDB character names as LunaTranslator does | Cached; entries appended, never rewritten mid-scene |
| C | 100–200-token scene summary | Cached; refreshed every 40–60 lines by a cheap background call |
| D | Last 10–20 dialogue turns as user/assistant pairs, with the speaker as structured metadata | Old turns dropped in batches, so the cache misses once rather than on every line |

GalTransl's advice applies to the glossary: inject terms only when they appear, split surnames from given names, and keep notes short to avoid hallucinated additions ([GalTransl](https://github.com/xd2333/GalTransl)). Pre-warm the cache when a game session starts.

Before any request, look up an SQLite translation memory keyed on NFKC-normalised text, speaker and game, with OCR confusables folded only in the key. A replayed backlog then never costs a second call. Segment VN boxes by terminal punctuation. Join line breaks inside a box. Batch manga pages as numbered bubbles.

### Fast means fast after the text stops moving

On a desktop with cloud translation, the budget looks like this:

| Stage | Budget |
|---|---|
| Capture plus change gate | Under 10 ms |
| Detection | 30–60 ms |
| Recognition | 5–25 ms per line |
| Settle wait | 150–300 ms, only when text animates |
| Translation | Time to first token |

The only measured time-to-first-token for a cheap model is Gemini 2.5 Flash-Lite at **0.31 s** ([Artificial Analysis](https://artificialanalysis.ai/models/gemini-2-5-flash-lite)). That makes "first translated words within about 500 ms of the text settling" a realistic target to verify in spike S3. Cached lines appear instantly.

The settle wait, not inference, dominates on typewriter-style VNs, and two inputs skip it entirely. Hooked text arrives as complete sentences, after Textractor's 500 ms flush ([textthread.cpp](https://raw.githubusercontent.com/Artikash/Textractor/master/host/textthread.cpp)). Enter or click triggers mark the moment the player has finished the line. A partial line can be translated speculatively in the background. It should be *shown* only once settled, though, because rewriting visible text breaks the stability users value most (see below).

## Two states and magnetic snapping keep the box unobtrusive

### Reading and Arrange are the only interaction modes

**Reading** is the default state:

- fully click-through: empty Wayland input region, `WS_EX_TRANSPARENT`, `ignoresMouseEvents`, or an empty X input shape;
- never activating;
- no visible chrome.

**Arrange** is the editing state. It shows a 1 px border, a grip, resize handles on every edge, and a small toolbar. It takes clicks but still never takes keyboard focus unless a text field opens, at which point Wayland interactivity switches to `on_demand`.

Users already understand pin, opacity, click-through and lock from Steam, Discord and Xbox Game Bar. Game Bar even keeps **separate opacity sliders for the click-through and interactive states** ([ElevenForum](https://www.elevenforum.com/t/adjust-transparency-of-xbox-game-bar-pinned-widgets-in-windows-11.14550)). Copy that: the box is faint while you play and solid while you move it.

Every input device gets a route into Arrange:

- a 24×24 px "grip pill" at the top edge (44×44 px on touch, per WCAG 2.5.8/2.5.5), the only clickable pixels in Reading mode;
- holding Alt or Option while the pointer is over the box;
- a rebindable global hotkey;
- the tray or menu-bar item;
- a gamepad chord.

Holding a modifier over the box requires polling the cursor and modifier keys, which Windows, macOS and X11 allow and Wayland deliberately does not. On Wayland the route is the grip pill or the hotkey.

The box leaves Arrange after a few idle seconds, on Esc, or on a click outside it. A hold-to-peek key fades the box to 0% so the original art shows through. That matters most in Cover mode, which by design hides the source.

### Placement uses snapping, anchors and per-game memory

In Arrange the whole box is the drag target. By Fitts's law that is the largest possible target, and screen edges act as "infinite targets" for a mouse, though not for touch ([NN/g](https://www.nngroup.com/articles/fitts-law/)). Snap magnetically within **10 px**, scaled for DPI. That is KWin's default snap zone ([KWin moving.ui](https://lxr.kde.org/source/plasma/kwin/src/kcms/options/moving.ui)). Snap targets are:

- screen edges and corners;
- the horizontal centreline, the classic subtitle position;
- the game window's edges;
- above all, **the edges of the captured or detected dialogue region**.

Show guide lines while dragging, and hold Shift to disable snapping.

WCAG 2.5.7 requires a non-dragging alternative to every drag ([WCAG 2.2](https://www.w3.org/TR/WCAG22/)). Provide three: a "Position" popover with a 3×3 placement grid plus "Over source text", arrow-key nudges (1 px, or 10 px with Shift), and D-pad nudges.

Offer three anchor modes in one control: "Stay where I put it", "Follow the game window" and "Cover the source text". Store the anchor, geometry, region and style per game, keyed by executable or window class and monitor layout, in logical units relative to the game window. Copy macOS Live Captions' "Restore Default Position" and auto-hide when idle ([Apple Support](https://support.apple.com/guide/mac-help/use-live-captions-mchldd11f4fd/mac)). Clamp the box to visible bounds whenever displays change, so it can never get lost on an unplugged monitor.

On Wayland, a move across monitors hands the panel between per-output surfaces using the output layout your fork exposes.

### Cover mode sits exactly on the dialogue box

Cover mode is the visual novel default:

- The box snaps to the capture region's rectangle.
- Its backplate is either the median colour sampled from the region's border pixels (LunaTranslator auto-samples, UGTLive colour-detects) or a frosted blur.
- Text auto-fits by binary-searching the font size between the readability floor and a maximum. If it still overflows at the floor, the box grows downward rather than shrinking text below the floor.
- It needs capture exclusion, already covered by window capture, to avoid reading its own output.

Torii shows the commercial form: the user places the window "directly over the game's dialogue box", and the border "only shows on hover" ([Torii](https://toriitranslate.com/visualnovel)). The ceiling is Google Lens, which erases the source text and redraws the translation in the original style in about 100 ms ([9to5Google](https://9to5google.com/2022/12/05/google-lens-translate-camera/)). For static VN boxes, offer inpainting as an advanced option later. Sampled fill gets most of the effect for a fraction of the cost.

"Looking great" comes from the blur hierarchy:

- KDE blur or `ext-background-effect-v1` where available: KWin 6.7, Mutter 51 and niri 26.04, but not Sway, Hyprland or COSMIC beta.8 per wayland.app ([ext-background-effect](https://wayland.app/protocols/ext-background-effect-v1));
- DWM Acrylic on Windows 11;
- `NSGlassEffectView` on macOS 26;
- otherwise a self-rendered blur of the frame the app has already captured.

Always pair blur with a tint, because blur lowers detail but not luminance.

### Readability defaults come from subtitle research

The "Clear" preset:

- white text with a 2–3 px dark outline;
- a near-black backplate at **50–60% opacity**, 8–12 px corner radius, and padding of about 0.6 em;
- a 0–100% opacity slider.

Ian Hamilton recommends a 50% letterbox by default and calls a drop shadow alone insufficient ([Game Developer](https://www.gamedeveloper.com/audio/how-to-do-subtitles-well-basics-and-good-practices)). Xbox's guidelines require a configurable solid background with 0–100% opacity, lines under 40 characters, at most two lines, text scalable to **200%**, and a live preview in context ([XAG 104](https://learn.microsoft.com/en-us/gaming/accessibility/xbox-accessibility-guidelines/104)).

An "Auto contrast" toggle, on by default, samples the background and raises backplate opacity until WCAG's 4.5:1 ratio (3:1 for large text) holds.

Sizes:

- **subtitle bar:** about **46 px at 1080p**, the Game Accessibility Guidelines figure ([GAG](https://gameaccessibilityguidelines.com/if-any-subtitles-captions-are-used-present-them-in-a-clear-easy-to-read-way/));
- **hard floor:** XAG 101's 26 px for console-distance screens and 18 px for close PC monitors ([XAG 101](https://learn.microsoft.com/en-us/gaming/accessibility/xbox-accessibility-guidelines/101));
- **line length:** at most 42 Latin characters in bar mode, following Netflix ([Netflix](https://partnerhelp.netflixstudios.com/hc/en-us/articles/217350977-English-USA-Timed-Text-Style-Guide)). VN Cover mode follows the box's own geometry.

Ship one Noto Sans family with full CJK coverage, an optional dyslexia-friendly font presented as a preference rather than a proven aid, and spacing sliders.

### Text updates must be stable, not clever

Google's CHI 2023 live-caption study with **123 participants** found that "users preferred stability over accuracy for previously displayed captions". Its fix appends new tokens and changes earlier text only when the line layout survives ([Google Research](https://research.google/blog/modeling-and-improving-text-stability-in-live-captions/)). The update rules follow from that:

- **New line:** keep the box geometry fixed and crossfade the text in 120–180 ms. NN/g puts feedback animation at about 100 ms and says that "at 500ms, animations start to feel like a real drag" ([NN/g](https://www.nngroup.com/articles/animation-duration/)). Swap instantly when Reduce Motion is on.
- **Streaming translation:** hold the old line until the first chunk of the new translation arrives, append tokens only, and never reflow earlier words.
- **Slow translation:** show a progress shimmer on the box edge only after 300–500 ms.
- **Errors:** never replace the last good translation with an error. Dim it and show a small badge with a one-tap fix ("API key invalid – fix", "Offline – using local model").
- **History:** the mouse wheel or D-pad steps back through earlier lines in place, and the box returns to live text when a new line arrives. A user requested exactly this because a separate panel "break[s] the reading flow" ([LunaTranslator #2233](https://github.com/HIllya51/LunaTranslator/issues/2233)).
- **Drafts:** do not flash a Tier 0 draft that the LLM then overwrites. Use Tier 0 only as a timeout fallback.

### Presets and a sixty-second first run

NN/g's test of 70 users found that up-front tutorials did not improve task success (91% against 94%) and made tasks feel *harder* ([NN/g](https://www.nngroup.com/articles/mobile-tutorials/)). The first run is therefore a short do-it flow:

1. Choose the target language; the OS language is preselected and the source is auto-detected.
2. Pick one card: Visual novel, Game, Manga, Books & web, or Anything.
3. Grant capture permission only when needed, after a screenshot of the exact OS dialog the user is about to see. On macOS, try `SCContentSharingPicker` first ([Apple](https://developer.apple.com/documentation/screencapturekit/sccontentsharingpicker)). On Wayland, show one portal dialog with "remember" ticked.
4. Click the game window.
5. Drag a box or press "Auto-detect dialogue box".

The first translation appears in Cover mode, with one coach-mark on the grip that disappears after the first move.

| Preset | Default mode | Capture cadence |
|---|---|---|
| Visual novel | Cover over the dialogue box, history wheel | Auto on settle, plus Enter/click trigger and hook ingest |
| Game | Subtitle bar plus hover Lookup | Region auto, plus on-demand Snapshot |
| Manga & comics | Snapshot in place, page batched | On demand per page turn |
| Books & web | Reader side panel or Lookup | On demand |
| Learning | Reader plus furigana plus hover lookup | Auto |

Keep about eight settings at the top level:

- target language;
- mode;
- text size;
- background opacity;
- font;
- show original (off, below, or on hover);
- hotkeys;
- engine (Local, Online, or API key).

Everything else goes under Advanced. LunaTranslator's 39 toolbar buttons are the anti-pattern ([LunaTranslator docs](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/alltoolbuttons.md)).

### Learners get selectable text without a browser

YomiNinja and mokuro made hover dictionaries work by placing real DOM text over the image so Yomitan could scan it ([mokuro overlay_generator.py](https://github.com/kha-white/mokuro/blob/master/mokuro/legacy/overlay_generator.py)). iced has no DOM, so that trick is unavailable. The substitute is the opt-in **Yomitan API** bridge at `127.0.0.1:19633`, with `/termEntries`, `/tokenize` and `/ankiFields` ([yomitan-api](https://github.com/yomidevs/yomitan-api)). Render the popups natively from the user's own dictionaries, keep per-word OCR geometry for hit-testing, and publish a texthooker-compatible WebSocket so existing mining setups keep working. This "learn mode" sits alongside "read mode" in the same overlay.

## Six test layers replace the missing accessibility tree

### Test layers

**L0, pure Rust tests.** Cover text normalisation, OCR fusion, dedup, layout, cache keys and hotkey parsing, with proptest properties such as "layout never exceeds the screen or region bounds" and "cache key is stable under NFKC and whitespace variants". Add cargo-fuzz targets for the IPC decoder, settings import, MT response parsers and PipeWire frame headers ([cargo-fuzz](https://rust-fuzz.github.io/book/cargo-fuzz.html)). Run Miri on pure-Rust `unsafe` code; it cannot execute most FFI ([Miri](https://github.com/rust-lang/miri)). Run AddressSanitizer nightly on Linux and macOS for the capture and inference FFI.

**L1, iced simulator and snapshots.** iced 0.14 shipped headless testing and first-class end-to-end tests. Its `Simulator` offers `click`, `typewrite`, `find` and `snapshot`, and `.ice` files can be recorded with `iced_tester` ([iced 0.14 release](https://github.com/iced-rs/iced/releases/tag/0.14.0), [iced_test](https://docs.iced.rs/iced_test/index.html)). Your fork's `iced_automation` door can drive the same scenarios ([fork commits](https://github.com/playtron-os/exwlshelleventloop/commits/master)). Keep golden snapshots for CJK and Latin text, outline styles and DPI scales.

**L2, platform window-property tests.** Accessibility automation cannot see iced widgets ([iced #552](https://github.com/iced-rs/iced/issues/552)), so assert the OS state directly:

- **Windows:** `GWL_EXSTYLE` includes TOPMOST, LAYERED, TRANSPARENT, NOACTIVATE and TOOLWINDOW; `WindowFromPoint` at the overlay's centre returns the window underneath; `GetWindowDisplayAffinity` returns `WDA_EXCLUDEFROMCAPTURE`; a WGC frame lacks the overlay's pixels.
- **macOS:** `ignoresMouseEvents`, window level and collection behaviour are set.
- **X11:** `xprop` shows `_NET_WM_STATE_ABOVE`, `xwininfo -shape` shows an empty input shape, and an `xdotool` click reaches the client underneath.
- **Headless sway:** `grim` screenshots show the overlay at the expected anchor and layer, and an injected click lands underneath.

**L3, pipeline end-to-end tests with a stimulus app.** A stimulus app renders known strings at a recorded monotonic T0. The translator emits debug-IPC events on the same clock: frame captured, OCR done, translation done, overlay presented. A mandatory regression test renders a translation over a fixture and asserts that OCR never returns the overlay's own text.

**L4, limited OS automation.** Use Appium or WinAppDriver, dogtail and `osascript` only for native dialogs: portals, permission prompts and file pickers.

**L5, benchmarks.** These are covered in the next subsections.

### CI matrix

| Tier | Trigger | Environment | Coverage |
|---|---|---|---|
| 1 | Every PR | Hosted `ubuntu-24.04`, `ubuntu-24.04-arm`, `windows-2025`, `windows-11-arm`, `macos-26`, `macos-26-intel` | fmt, clippy, `cargo deny`, L0, L1 snapshots, fixture OCR/MT pipeline tests with recorded API cassettes, CodSpeed simulation-mode microbenchmarks |
| 2 | Nightly / merge queue | Linux containers with Mesa llvmpipe, `dbus-run-session` and PipeWire: sway (`WLR_BACKENDS=headless`, `WLR_RENDERER=pixman`), `weston --backend=headless`, `mutter --wayland --headless --virtual-monitor`, Xvfb or `xwfb-run`; plus the fork repositories' new Windows/macOS jobs | L2 on every Linux backend path, GNOME/XWayland fallback, fuzzing with a time budget, ASan, model-download fault injection |
| 3 | Release candidates + nightly performance | Self-hosted: auto-logon interactive Windows 11 box, signed-build Mac, Linux GPU boxes | Real WGC/SCK capture and exclusion, end-to-end p95 against a rolling baseline, power scenarios |
| Weekly | Scheduled | Hosted | Cassette re-record against live APIs, diffing metric scores rather than strings; Hugging Face canary that resolves every pinned model hash |

GitHub's hosted runners cover every target architecture, free for public repositories ([runner-images](https://github.com/actions/runner-images), [GitHub runner docs](https://docs.github.com/en/actions/reference/runners/github-hosted-runners)). Hosted macOS images pre-grant Screen Recording to `/bin/bash` ([configure-tccdb-macos.sh](https://github.com/actions/runner-images/blob/main/images/macos/scripts/build/configure-tccdb-macos.sh)), so ScreenCaptureKit tests launched from bash might pass in CI. Whether hosted Windows jobs run in an interactive session that WGC needs is undocumented; GitLab notes that service runners sit in session 0 at 1024×768 ([gitlab-runner MR](https://gitlab.com/gitlab-org/gitlab-runner/-/merge_requests/4994/commits)). Spike S8 answers the macOS question and S7 the Windows one. Until Phases 3 and 4, the Windows and macOS Tier 1 jobs run only `cargo check` and the core unit tests, so the build never silently rots on platforms that have not shipped yet.

Headless compositors are documented for wlroots ([env vars](https://github.com/swaywm/wlroots/blob/master/docs/env_vars.md)) and Mutter ([Phoronix](https://www.phoronix.com/news/GNOME-40-Headless-Virtual)). Never gate on wall-clock time from shared runners.

### Accuracy benchmarks

Build three corpora:

1. **A synthetic generator modelled on manga-ocr's.** It renders HTML text vertically or horizontally, with `<ruby>` furigana and stroke or shadow outlines, onto game-like backgrounds, at about 17 minutes per 10k images on 16 threads ([generator](https://github.com/kha-white/manga-ocr/tree/master/manga_ocr_dev/synthetic_data_generator)). Sweep fonts, including pixel fonts, sizes from 10 to 48 px, DPI scales, compression artefacts and partially revealed typewriter text, and store the seed with every sample.
2. **A private corpus of real visual novel, game, e-reader and manga screenshots** with hand-labelled ground truth. Keep it out of the public repository for copyright reasons.
3. **Manga109-s**, used strictly within its licence ([Manga109 paper](https://arxiv.org/abs/2005.04425)).

Score OCR with CER after NFKC normalisation, with and without furigana, and gate CI per bucket (for example "vertical+furigana" or "outlined over busy background"), not on the global mean.

For translation, build an internal set of about 300 VN lines with references. Score with chrF through sacreBLEU's `ja-mecab` tokenizer, recording its signature ([sacreBLEU](https://github.com/mjpost/sacrebleu)), and with **MetricX-24, which is Apache-2.0** ([metricx](https://github.com/google-research/metricx)). xCOMET is CC-BY-NC-SA and suitable only for internal comparisons ([XCOMET-XL](https://huggingface.co/Unbabel/XCOMET-XL)). GEMBA-MQM-style LLM judging is a secondary ranking signal, never a gate ([arXiv 2310.13988](https://arxiv.org/abs/2310.13988)). Make cloud MT tests deterministic with `rvcr` cassettes in replay mode ([rvcr](https://docs.rs/rvcr)). This eval set also answers the open question of which model to default to, since VNTL has not been updated for 2025–26 models.

### Latency and power benchmarks

Wrap each stage in named `tracing` spans: `capture.frame`, `preprocess`, `ocr.detect`, `ocr.recognize`, `translate` (with `cache_hit` and `provider` fields), `overlay.layout` and `overlay.present`. In development, view them through tracing-tracy, which must stay feature-gated out of release builds because it broadcasts on the network ([tracing-tracy](https://docs.rs/tracing-tracy/latest/tracing_tracy/)). In CI, export them to JSON for p50/p95/p99 reports.

Measure true end-to-end latency with the stimulus app's T0 and the debug event on the same clock. Use WGC's `SystemRelativeTime` on Windows. Spot-check with a high-speed phone camera, because an excluded overlay cannot be captured by software.

Run microbenchmarks under CodSpeed's simulation mode, which stays stable on noisy runners ([CodSpeed](https://codspeed.io/docs/benchmarks/rust)). Measure power in a fixed 10-minute scenario (app off, idle, and translating every 3 s):

- **Linux:** RAPL `energy_uj` ([kernel powercap](https://www.kernel.org/doc/html/latest/power/powercap/powercap.html)).
- **macOS:** `powermetrics --show-process-energy` ([ss64](https://ss64.com/mac/powermetrics.html)).

Report joules per translated line and idle milliwatts.

### Device lab built around your three machines

| Priority | Configuration | Hardware | What it proves |
|---|---|---|---|
| P0 | Windows 11 x64, mixed-DPI dual monitor, HDR on | A real Windows desktop | WGC plus `WDA_EXCLUDEFROMCAPTURE`, DirectComposition alpha, NOACTIVATE, HDR tone-mapping, DPI moves |
| P0 | Clean Windows 11 VM with Smart App Control on | Hyper-V on the same machine | Signed installer, SmartScreen and Smart App Control first run |
| P0 | macOS 26, Retina plus external display, fullscreen Space, Stage Manager | A Mac | NSPanel over fullscreen, SCK exclusion, TCC and monthly re-prompt (`tccutil reset ScreenCapture`), Vision and Translation shim |
| P1 | macOS 15 | Second volume or VM on a Mac | Translation before the headless initialiser, pre-Tahoe permissions |
| P0 | COSMIC Wayland on NixOS | Your workstation | Layer-shell v5, ext-image-copy-capture toplevel, portal persistence, CLI-bound hotkeys, no compositor blur |
| P0 | KDE Plasma 6.6+ and GNOME 48+ sessions | Same workstation, as NixOS specialisations | `excludeFromCapture`, GlobalShortcuts portal; GNOME XWayland fallback and fractional scaling |
| P1 | Sway 1.11, Hyprland 0.52+, niri; an Xorg session | Same workstation | ext-capture vs screencopy, Hyprland manual binds, X11 ABOVE and input shape |
| P1 | Windows 11 ARM64 | `windows-11-arm` runner plus a borrowed Snapdragon X device | ARM64 build, ort execution providers |
| P2 | Windows 10 22H2 | VM | Permanent yellow border, `WDA` behaviour |

Run each Linux configuration as both a native build and the Flatpak. The content matrix covers:

- **VN engines:** KiriKiri under Proton, Ren'Py, Unity, TyranoBuilder, RPG Maker MV/MZ;
- **Fullscreen modes:** exclusive, borderless and windowed on Windows;
- **E-readers:** Kindle for PC/Mac, Kobo and calibre. Protected windows may capture black.
- **Manga:** browser and manga web readers;
- **Browsers:** with hardware acceleration on and off.

### Release QA

| Gate | Check |
|---|---|
| Install | Clean VM per channel; `signtool verify /pa`, `spctl -a -vv`, `stapler validate`, `flatpak info`; expected "unrecognized" warnings documented |
| Permissions | macOS prompt and monthly path; portal dialog and restore token survive a restart; GlobalShortcuts binding on KDE/GNOME; Hyprland and COSMIC manual-bind docs |
| Models | Fresh download, resume, corruption rejection, offline, mirror failover, licence notice shown |
| Overlay | On top of a fullscreen VN, click-through, Arrange move and resize, multi-monitor move, DPI change, monitor hot-unplug, sleep/resume, never steals focus |
| Exclusion | No self-OCR loop on any platform; behaviour in OBS or Discord share documented per OS |
| Hotkeys | Register, detect conflicts, rebind, fire while a game has focus |
| Performance | End-to-end p50/p95 within budget; idle CPU and power within budget |
| Update | N−1 to N delta; a failed update leaves a runnable app; distro builds never self-update |
| Uninstall | No orphaned autostart entries; models optionally removed |
| Accessibility and i18n | UI scaling, high-contrast theme, CJK fonts present on Flatpak runtimes and NixOS |

## Signed per-OS installers ship the app; models download on demand

| Platform | Artifacts | Signing | Channels | Updates |
|---|---|---|---|---|
| Windows x64/ARM64 | Velopack `Setup.exe` (per-user, no UAC) or NSIS/MSI via cargo-packager | Azure Artifact Signing or an OV certificate in a cloud HSM; sign every PE file including `onnxruntime.dll` | GitHub Releases, Microsoft Store, winget | Velopack deltas; Store and winget builds have self-update off |
| macOS arm64/x64 | Signed `.app` in a signed DMG | Developer ID, hardened runtime, `notarytool` or `rcodesign`, staple | GitHub, Homebrew cask | Sparkle 2 (EdDSA) or Velopack |
| Linux | Flatpak, AppImage, `.deb`, AUR PKGBUILD, Nix flake with NixOS module | Flathub builds from source | Flathub, GitHub, AUR, nixpkgs | Velopack for AppImage; distro channels have self-update off |

**Windows.**

- Artifact Signing starts at **$9.99 a month**. It is available to organisations in the US, Canada, EU, UK and several other countries, but to individual developers only in the US and Canada ([Artifact Signing FAQ](https://learn.microsoft.com/en-us/azure/artifact-signing/faq)).
- Microsoft now states that "EV certificates no longer bypass SmartScreen". Reputation "can take several weeks and hundreds of clean installs". On Windows 11, Smart App Control blocks unsigned files that have no reputation ([SmartScreen guide](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation)).
- Store apps are "never subject to SmartScreen download warnings", and registration has been free for individuals since September 2025 ([Windows blog](https://blogs.windows.com/windowsdeveloper/2025/09/10/free-developer-registration-for-individual-developers-on-microsoft-store/)). That makes the Store the fastest route to warning-free installs.

**macOS.** Notarisation requires a Developer ID certificate, the hardened runtime and `notarytool` ([Apple](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution)). `rcodesign` can notarise from Linux CI ([rcodesign](https://gregoryszorc.com/docs/apple-codesign/main/apple_codesign_rcodesign_notarizing.html)). Sequoia removed the Control-click bypass ([Apple news](https://developer.apple.com/news/?id=saqachfa)), and Homebrew is removing unsigned casks by September 2026 ([Workbrew](https://workbrew.com/blog/what-homebrew-5-0-0-means-for-your-mac-fleet)). Defer the Mac App Store, because sandboxed global hotkeys are ambiguous.

**Linux.**

- **Flathub** requires building from source, portals wherever one exists, and minimal static permissions. It rejects desktop-environment extensions ([Flathub requirements](https://docs.flathub.org/docs/for-app-authors/requirements)). The GNOME Shell extension therefore ships through extensions.gnome.org.
- **AppImage** needs libfuse2 on current Ubuntu ([AppImage docs](https://docs.appimage.org/user-guide/troubleshooting/fuse.html)) and `appimage-run` on NixOS ([NixOS wiki](https://wiki.nixos.org/wiki/Appimage)).
- **Tooling:** Velopack produces installers and delta updates on all three OSes, but only an AppImage on Linux ([Velopack](https://docs.velopack.io/packaging/overview)). cargo-packager covers DMG, deb, AppImage, pacman, NSIS and MSI ([cargo-packager](https://github.com/crabnebula-dev/cargo-packager)). cargo-dist has no DMG, cask or Flatpak support ([cargo-dist book](https://axodotdev.github.io/cargo-dist/book/installers/index.html)).

**Models** live outside every package. A `models.toml` manifest records each model's repository, full commit hash, file list, size, SHA-256, SPDX licence and commercial-use flag. The downloader works in four steps:

1. Resolve Hugging Face first, then mirrors.
2. Stream to a `.partial` file with HTTP Range resume.
3. Verify the SHA-256.
4. Rename atomically into the platform data directory.

Configure the Rust `hf-hub` client explicitly. It "does not read environment variables automatically" and defaults to a cache relative to the working directory ([hf-hub](https://github.com/huggingface/hf-hub)). A CI check fails any build in which a default-downloadable model carries an NC licence. `cargo deny` gates crate licences and advisories, and `cargo about` generates third-party notices ([cargo-deny](https://embarkstudios.github.io/cargo-deny/checks/licenses/index.html)). The optional Windows hook helper gets its own signed package and release channel, so antivirus heuristics aimed at DLL injection never touch the main app.

## Linux ships first, with spikes ahead of each platform

The roadmap ships Linux first, then Windows, then macOS. Each spike runs before the feature work it de-risks: the Linux spikes in Phase 0, the throwaway Win32 and AppKit prototypes before the surface API freezes, and the Windows and macOS spikes at the start of their own phases.

| Spike | Phase | Riskiest assumption | Pass criterion | Fallback if it fails |
|---|---|---|---|---|
| S1 | 0 | The GNOME XWayland fallback is good enough | Stays above a fullscreen Wayland game on GNOME 48–51 with no focus theft and acceptable sharpness at 125–150% scaling | GNOME Shell extension companion |
| S2 | 0 | Local OCR is accurate and fast on desktop hardware | Dialogue-box OCR p95 under 150 ms on a laptop CPU; per-bucket CER targets set from the 300-crop labelled set (PP-OCRv6 tiny/small, meikiocr, manga-ocr) | GPU execution providers, cloud two-pass refinement, or a Japanese-only meikiocr default |
| S3 | 0 | Translation's first words arrive fast | Cloud p95 time-to-first-token ≤400 ms from EU, US and Asia (Haiku 5.5 at `effort: low`, Sonnet 5.5, Gemini 3.1 Flash-Lite, GPT-5.4-nano, DeepL `latency_optimized`); local ≤1 s with a warm KV cache on a desktop GPU; confirm whether Haiku 5.5 thinking can be disabled | Change the default provider; for local translation, use a Tier 0 fallback with an async LLM upgrade |
| S4 | 0 | Sandboxed builds keep the overlay and capture | Flatpak gets layer-shell and portal capture on KDE, COSMIC, Hyprland and GNOME | Native packages first on the affected compositors; xdg-toplevel fallback |
| S5 | 0 | The overlay can learn where the game window is on Wayland | Follow and Cover modes stay aligned with a fullscreen game on every layer-shell compositor, and with a windowed Wine/Proton game on at least KDE and COSMIC | Manual placement in Arrange, re-done when the window moves |
| S6 | 1, before the surface API freeze | The surface API maps onto Win32 and AppKit unchanged | Throwaway Win32 and AppKit prototypes each show an iced_wgpu frame in a click-through, non-activating overlay window, driven only through the overlay-surface parameters | Change the API before it is frozen at Linux 1.0 |
| S7 | Opens 3 | The Win32 backend renders a transparent, non-activating, click-through overlay on Windows 11 that is excluded from capture, and CI can exercise WGC | Per-pixel alpha via `DxgiFromVisual`; clicking, Reading/Arrange toggles and re-shows leave game focus unchanged; overlay absent from WGC frames; PresentMon shows no lost independent flip; WGC works on `windows-2025` | Use wgpu's Vulkan backend on Windows, or host only the overlay surface in raw DirectComposition; an auto-logon Windows box for CI |
| S8 | Opens 4 | The AppKit backend floats an NSPanel over a macOS 26 fullscreen Space without activating, and CI can exercise SCK | Visible over a fullscreen game or video; app never activates; panel never becomes key after a hide and re-show; SCK filter drops it; SCK works from a bash-launched binary on `macos-26` | A thin Swift NSPanel host that composites a wgpu-rendered IOSurface; a self-hosted Mac for CI |

The phases carry exit criteria rather than week estimates. The detailed checklist lives in [`ROADMAP.md`](../ROADMAP.md).

| Phase | Scope | Exit criterion |
|---|---|---|
| 0: Foundations and Linux spikes | Workspace and platform traits; CI that builds and tests Linux fully and runs `cargo check` plus the core unit tests on Windows and macOS from day one; Windows and macOS jobs in the fork's CI; synthetic OCR generator and 300-line MT eval set; spikes S1–S5 | Go/no-go for S1–S5 written down; every PR green on Linux, Windows and macOS |
| 1: Linux MVP on layer-shell desktops | Full pipeline and five-stage gate; WebSocket hook ingest (cheap, exact text, and a test harness for translation); Subtitle mode; Reading/Arrange; bundled OCR; Haiku 5.5, DeepL, OpenAI-compatible and Bergamot backends; translation memory; per-game profiles; the platform-neutral surface API on the Wayland backend (KDE, COSMIC, wlroots, Hyprland, niri); CI Tiers 1–2; spike S6 | Daily use on your workstation |
| 2: Linux 1.0 | X11 backend for X11 sessions and GNOME, with the no-panic layer-shell fallback; surface API frozen once X11 and the S6 prototypes have shaped it; Cover mode; onboarding and presets; llama.cpp Vulkan tier for desktop GPUs with first-run hardware benchmark; packaging for Flathub, AppImage, AUR, `.deb` and a Nix flake; Linux release QA | Linux 1.0 published on every Linux channel |
| 3: Windows | Spike S7; Win32 backend; WGC capture; DirectComposition swapchain in iced_wgpu; signing, Velopack, Microsoft Store and winget; Windows release QA | Signed Windows release that passes the release-QA gates |
| 4: macOS | Spike S8; AppKit backend; ScreenCaptureKit capture; Swift bridge for Vision and Translation; notarisation and Homebrew cask; macOS release QA | Notarised macOS release that passes the release-QA gates |
| 5: Ongoing | Learner layer (Yomitan API, furigana, Anki); manga page-batched Snapshot; VLM quality mode; inpainting; Proton-prefix hook helper; GNOME Shell extension; hosted relay (if chosen) | — |

## Forks, platform restrictions and content policy carry the open risks

**Fork risk.** The fork is your biggest asset and your biggest liability. The exwlshelleventloop fork is 194 commits ahead of and 216 behind upstream, and its commits come almost entirely from one author ([compare](https://github.com/waycrate/exwlshelleventloop/compare/master...playtron-os:exwlshelleventloop:master)). Upstream merged layer-shell and session-lock into `iced_exwlshell` 0.21 and is very active ([CHANGELOG](https://github.com/waycrate/exwlshelleventloop/blob/master/CHANGELOG.md)). Translator-driven patches should go upstream: graceful fallback and the DirectComposition swapchain. That reduces how much drift you have to carry. The surface API and the X11, Win32 and AppKit backends add drift of their own, so keep them in separate crates beside `layershellev`. No rebase roadmap was found.

**Platform restrictions.**

- **Flatpak:** compositors that implement security-context can refuse layer-shell and capture protocols to sandboxed clients ([Noctalia docs](https://docs.noctalia.dev/umbriel/security/)), which could break the Flatpak build on exactly the compositors that matter.
- **macOS 26:** whether Tahoe changed the monthly re-prompt is unverified, and so is whether the picker path avoids it.
- **Windows 10:** WGC always draws the yellow border there.

**OCR.** There is **no public benchmark** for OCR on Japanese game or VN screenshots, so S2's labelled set is not optional. meikiocr's vertical support is still beta ([meikiocr](https://github.com/rtr46/meikiocr)), and the manga-ocr ONNX re-export licence needs confirming.

**Translation policy and licences.** These are an underrated risk for a visual novel audience:

- Gemini's child-safety blocks cannot be adjusted ([Gemini safety settings](https://ai.google.dev/gemini-api/docs/safety-settings)).
- Refusal rates for Anthropic and OpenAI on adult VN text were not measured.
- Sugoi v4 and HY-MT1.5 licences are unclear, and the Hunyuan licence excludes the EU, UK and South Korea ([canirun.ai](https://canirun.ai/license/tencent-hunyuan-community/)).

Measure refusals in the S3 eval, and make sure the local tier can carry adult content on its own.

**Accessibility.** Without AccessKit in iced, the settings window fails screen-reader users and blocks UIA/AT-SPI-driven testing.

**Competition and power.** Sugoi Lens V3's real Linux capability is unknown. The power cost of a full-output transparent layer surface has not been measured either.

**Open decisions.**

- **App licence.** A permissive licence lets anyone reuse and embed the code, but rules out copying from the GPL-3.0 ecosystem, so its algorithms must be reimplemented from their behaviour. GPL-3.0 lets you reuse that ecosystem's code directly, and in return binds everyone who builds on yours to the GPL.
- **A project-hosted LLM relay.** It would give non-technical users LLM-quality translation without an API key. At Haiku 5.5 prices that costs a few cents per reading hour per user, and on a personal project someone has to pay it: you, or users through donations or a subscription. A relay also makes you answerable for abuse (rate limits and protecting the key's quota), privacy (other people's screen text passes through your server) and provider content policies. A bring-your-own-key design avoids all three.

## Conclusion

Most cross-platform overlay problems collapse into one rule: capture the game window, then draw on top of it. On almost every platform that single rule makes Cover mode possible, gives free exclusion from capture, and keeps per-game regions valid when windows move. On layer-shell compositors your existing fork code already does almost everything the overlay needs. On Windows and macOS every overlay behaviour is a window property reachable from Rust, so native Win32 and AppKit backends inside iced_layershell can own that state instead of fighting winit for it. GNOME, with no layer-shell and an XWayland-only route, is the real outlier, and the X11 backend that serves it is also the first test of the surface API.

Haiku 5.5's pricing changes the engine debate too. Reading and translating a dialogue crop in one vision call now costs about the same as text-only translation. The case for local OCR now rests on latency, privacy, offline use and box geometry rather than cost. That is a reason to keep the pipeline's OCR and translation stages swappable, and to settle the defaults with your own measurements from S2 and S3 rather than with today's assumptions. The project's success depends less on any single model than on two things that compound over time: a fork stack kept close to upstream, and a benchmark corpus the project owns.
