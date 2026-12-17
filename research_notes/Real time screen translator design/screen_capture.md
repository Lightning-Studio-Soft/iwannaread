# Low-latency screen/window capture on every desktop platform, and excluding our own overlay (state as of Oct 2026)

Research note: researched 2026-10-08. Primary sources are Microsoft Learn, Apple developer docs (read from their JSON endpoints to get exact `introducedAt` versions), freedesktop portal docs, wayland.app (auto-generated compositor support tables), and the **source code** of OBS Studio, gamescope, KWin, xdg-desktop-portal-wlr/-kde/-cosmic, xcap, and libwayshot, all fetched on 2026-10-08. The session's web-search budget ran out partway through, so some items that needed open-ended search (niri/Hyprland changelogs, Mutter damage metadata, macOS 26 permission changes) are listed under Gaps instead of being confirmed.

---

## 1. Windows 10/11: which capture API, border/cursor control, exclusive fullscreen, HDR, and self-exclusion

### Takeaway
Use **Windows.Graphics.Capture (WGC)** as the main path. Create items without the picker through `IGraphicsCaptureItemInterop::CreateForWindow/CreateForMonitor` (Win10 1903+). On Win11 24H2+, also use `MinUpdateInterval` and dirty regions. Keep **DXGI Desktop Duplication (DDA)** as a monitor-only fallback for edge cases. Mark the overlay with **`SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)`** (Win10 2004+), which removes it from capture entirely, so the content underneath shows through. The yellow border can only be turned off on builds ≥ 10.0.20348, which in practice means Windows 11. On Windows 10 the border stays when WGC is used. Use `windows-capture` (2.0.1, Aug 2026) as the Rust crate.

### Cited Findings
**WGC basics and version gates**
- WGC (`GraphicsCaptureSession`) exists from Windows 10 1803 (10.0.17134). `IsCursorCaptureEnabled` was added in 2004 (SDK 19041). Session properties now include `DirtyRegionMode`, `IncludeSecondaryWindows`, `IsBorderRequired`, `IsCursorCaptureEnabled`, and `MinUpdateInterval`. — [MS Learn: GraphicsCaptureSession](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession)
- Win32 apps can create a `GraphicsCaptureItem` for a specific HWND or HMONITOR with no picker UI through `IGraphicsCaptureItemInterop::CreateForWindow` / `CreateForMonitor`. Minimum is Windows 10 1903 (build 18362). — [MS Learn: IGraphicsCaptureItemInterop](https://learn.microsoft.com/en-us/windows/win32/api/windows.graphics.capture.interop/nn-windows-graphics-capture-interop-igraphicscaptureiteminterop)
- The system draws a yellow notification border around each item being captured. Frames come from a `Direct3D11CaptureFramePool` as D3D11 surfaces, in `B8G8R8A8` by default. The underlying surface is always the pool size, so apps should copy out a sub-rect using `ContentSize`. `Recreate` is needed on resize or device loss. — [MS Learn: Screen capture](https://learn.microsoft.com/en-us/windows/apps/develop/media-authoring-processing/screen-capture)
- **HDR:** "On systems with Windows HD color enabled, the content pixel format might not necessarily be DXGI_FORMAT_B8G8R8A8_UNORM. To avoid pixel overclipping (i.e. the captured content looks washed out)… consider using DXGI_FORMAT_R16G16B16A16_FLOAT…" Tone mapping to SDR is then the app's job. — [MS Learn: Screen capture](https://learn.microsoft.com/en-us/windows/apps/develop/media-authoring-processing/screen-capture)
- OBS does exactly this. It picks `DXGI_FORMAT_R16G16B16A16_FLOAT` when the monitor is HDR and treats it as `GS_CS_709_EXTENDED`. — [OBS libobs-winrt/winrt-capture.cpp](https://github.com/obsproject/obs-studio/blob/master/libobs-winrt/winrt-capture.cpp)

**Yellow border**
- `IsBorderRequired` exists from "Windows 10, version 2104 (introduced in 10.0.20348.0)", UniversalApiContract v12. To disable the border, the app "must get consent from the user by calling `GraphicsCaptureAccess.RequestAccessAsync`, passing in … `GraphicsCaptureAccessKind.Borderless`, which displays a prompt." Packaged apps must declare the `graphicsCaptureWithoutBorder` capability. If the user denies, setting false "will succeed, but the value will be ignored". If *another* app sets `IsBorderRequired=true` for the same item, the border is shown. — [MS Learn: IsBorderRequired](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.isborderrequired)
- OBS is an unpackaged Win32 app. It checks `ApiInformation::IsPropertyPresent("…GraphicsCaptureSession", "IsBorderRequired")`, calls `GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless).get()`, then `session.IsBorderRequired(false)`. It also toggles `IsCursorCaptureEnabled`. — [OBS winrt-capture.cpp](https://github.com/obsproject/obs-studio/blob/master/libobs-winrt/winrt-capture.cpp)
- A handmade.network discussion of the `wcap` recorder reports that unpackaged Win32 apps can set `IsBorderRequired(false)` through `IGraphicsCaptureSession3` without a user prompt. This is a secondary source, from a search summary. — [handmade.network wcap thread](https://handmade.network/forums/t/8701-wcap/2)
- xcap's WGC backend also sets `IsBorderRequired`. — [xcap src/windows/wgc.rs](https://github.com/nashaofu/xcap/blob/master/src/windows/wgc.rs)

**New Win11 24H2 (SDK 26100) features relevant to us**
- `GraphicsCaptureSession.DirtyRegionMode` (enum `GraphicsCaptureDirtyRegionMode` = `ReportOnly` 0 / `ReportAndRender` 1, UniversalApiContract v19) and `Direct3D11CaptureFrame.DirtyRegions` / `DirtyRegionMode` are documented only for the `winrt-26100`+ monikers, i.e. Windows 11 24H2 SDK and later. — [DirtyRegionMode](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.dirtyregionmode), [GraphicsCaptureDirtyRegionMode](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturedirtyregionmode), [Direct3D11CaptureFrame](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.direct3d11captureframe)
- `GraphicsCaptureSession.MinUpdateInterval` (TimeSpan) is also documented for 26100+ only. The reference page has no remarks. — [MinUpdateInterval](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.minupdateinterval)

**DXGI Desktop Duplication (DDA)**
- DDA returns whole-**output** (monitor) images as DXGI surfaces, always `B8G8R8A8_UNORM` with `DuplicateOutput`. It provides `GetFrameDirtyRects` and `GetFrameMoveRects` metadata. Under load, the OS may coalesce dirty rects so that they "cover pixels that it has not actually updated". The pointer is reported separately (position plus shape), and the app may have to draw it. Rotated modes deliver unrotated surfaces. — [MS Learn: Desktop Duplication API](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/desktop-dup-api)
- Constraints: the device must be created on the adapter that owns the output (this matters on hybrid-GPU laptops). The default limit is **4 concurrent duplicating processes** per session (`DXGI_ERROR_NOT_CURRENTLY_AVAILABLE`). Calls fail with `DXGI_ERROR_UNSUPPORTED` in 8bpp/non-DWM modes, and the app must re-create after desktop switches or mode changes. `E_ACCESSDENIED` is returned on the secure desktop (UAC) unless running as LOCAL_SYSTEM. One duplication per output per process. — [MS Learn: IDXGIOutput1::DuplicateOutput](https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_2/nf-dxgi1_2-idxgioutput1-duplicateoutput)
- `IDXGIOutput5::DuplicateOutput1` lets you receive "the original back buffer format used by a running fullscreen application" (e.g., R10G10B10A2/FP16). This avoids the conversion to 32-bit BGRA and keeps the full gamut. — [MS Learn: DuplicateOutput1](https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_5/nf-dxgi1_5-idxgioutput5-duplicateoutput1)

**GDI BitBlt / PrintWindow**
- OBS's window capture offers "BitBlt" and "Windows 10 (WGC)" methods. In Auto mode it picks WGC for Chromium/UWP-style window classes (`wgc_partial_match_classes` such as "Chrome") and BitBlt otherwise. — [OBS plugins/win-capture/window-capture.c](https://github.com/obsproject/obs-studio/blob/master/plugins/win-capture/window-capture.c)
- OBS KB describes BitBlt as "less efficient but may help with certain programs" and does **not** recommend Window Capture for games. It points to the hook-based Game Capture instead. — [OBS KB: Window Capture Sources](https://obsproject.com/kb/window-capture-sources)
- xcap's Windows backend uses GDI `BitBlt` + `PrintWindow` (gdi.rs) as well as WGC (wgc.rs). — [xcap src/windows](https://github.com/nashaofu/xcap/tree/master/src/windows)

**Exclusive fullscreen games**
- Fullscreen Optimizations (Windows 10+): "your game believes that it is running in Fullscreen Exclusive, but behind the scenes, Windows has the game running in borderless windowed mode." DWM gives the game near-FSE performance while still composing. Users can opt out per-exe through Compatibility → "Disable Fullscreen Optimizations". — [Microsoft DirectX blog: Demystifying Full Screen Optimizations](https://devblogs.microsoft.com/directx/demystifying-full-screen-optimizations/)
- DDA does not support non-DWM desktop modes (`DXGI_ERROR_UNSUPPORTED`) and must be re-created after mode changes. — [DuplicateOutput](https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_2/nf-dxgi1_2-idxgioutput1-duplicateoutput)

**Excluding our own overlay**
- `SetWindowDisplayAffinity(hWnd, WDA_EXCLUDEFROMCAPTURE /*0x11*/)`: "The window is displayed only on a monitor. Everywhere else, the window does not appear at all." It was introduced in Windows 10 2004. On earlier versions it behaves like `WDA_MONITOR`, where the window shows with no content, i.e. black. The hWnd must be a **top-level window belonging to the calling process**. It "works only when the Desktop Window Manager (DWM) is composing the desktop" and is "not a security feature". — [MS Learn: SetWindowDisplayAffinity](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowdisplayaffinity)
- Electron's `setContentProtection` uses `WDA_EXCLUDEFROMCAPTURE`. The docs say the change takes effect at the next DWM composition cycle, not immediately. Protection also applies in remote sessions (Chromium feature `AllowWindowCaptureExclusionInRemoteSessions`). — [Electron BrowserWindow docs](https://www.electronjs.org/docs/latest/api/browser-window)

**Rust crates (Windows)**
- `windows-capture` 2.0.1 (crates.io updated 2026-08-08, ~1.5M recent downloads) has both a WGC backend and a `dxgi_duplication_api` module. Settings include `CursorCaptureSettings`, `DrawBorderSettings`, `DirtyRegionSettings`, `MinimumUpdateIntervalSettings`, `SecondaryWindowSettings`, and `ColorFormat`. It also has a picker and a HW encoder. MIT licensed, ~514 stars. — [GitHub windows-capture](https://github.com/NiiightmareXD/windows-capture), [docs.rs](https://docs.rs/windows-capture/latest/windows_capture/), [crates.io](https://crates.io/crates/windows-capture)
- `xcap` 0.9.8 (updated 2026-08-01) on Windows uses GDI (BitBlt/PrintWindow) and WGC. It also has DXGI and WGC video-recorder modules (`dxgi_video_recorder.rs`, `wgc_video_recorder.rs`). — [xcap src/windows](https://github.com/nashaofu/xcap/tree/master/src/windows), [crates.io xcap](https://crates.io/crates/xcap)

### Inferences
- **Border on Windows 10:** `IsBorderRequired` needs build ≥ 20348. Windows 10 client builds are 1904x (21H2/22H2 = 19044/19045), so **Win10 users will always see the yellow border with WGC**. Options on Win10: accept the border, or use DDA, which has no border, for monitor/region capture.
- **Recommended Windows pipeline:**
  - Single game window: WGC `CreateForWindow(game_hwnd)`. This captures only the game's own visual tree, so our overlay is excluded even without display affinity, and it works when the game is partially occluded.
  - Region: WGC `CreateForMonitor` plus a GPU crop (`CopySubresourceRegion`) of the selected rect, then a staging-texture readback of only that rect.
  - Use a frame-pool size of 1–2. Call `TryGetNextFrame` on a timer (2–20 Hz), or set `MinUpdateInterval` (24H2+) so DWM doesn't push 60–240 fps.
  - Overlay: always set `WDA_EXCLUDEFROMCAPTURE`. It covers monitor capture through WGC, DDA, and BitBlt alike, since it is enforced by DWM. Verify in testing whether it holds for the specific overlay window style (layered/transparent/topmost click-through).
- WGC window capture of a **true** FSE game (FSO disabled, or legacy D3D9 exclusive mode) is likely to produce black or stale frames because DWM isn't composing. DDA on that monitor is the fallback. Expect `DXGI_ERROR_ACCESS_LOST` around mode switches.
- **DPI:** WGC/DDA sizes are physical pixels. The app should be Per-Monitor-v2 DPI aware so that `GetWindowRect`/`DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS)` and overlay coordinates agree with captured pixels. Not checked against a source in this session.
- `PrintWindow` with `PW_RENDERFULLCONTENT` can capture DirectComposition/hardware-accelerated windows on 8.1+, but it is synchronous and slow (it sends WM_PRINT-like work to the target thread). It is unsuitable at 20 Hz for games. This is general knowledge, not checked against a source in this session.

### Gaps
- No official Microsoft statement found on whether `RequestAccessAsync(Borderless)` shows a prompt for **unpackaged** apps. OBS calls it unconditionally, and community reports say no prompt appears. Needs a hands-on test on Win11 23H2/24H2/25H2.
- `IncludeSecondaryWindows` minimum version and the semantics of `DirtyRegionMode.ReportOnly` vs `ReportAndRender` are undocumented (no remarks on MS Learn).
- No authoritative latency or CPU numbers comparing WGC, DDA, and BitBlt were found. Measure it ourselves.
- Whether WDA_EXCLUDEFROMCAPTURE behaves correctly for `WS_EX_LAYERED | WS_EX_TRANSPARENT` topmost overlay windows on all builds is not documented.

---

## 2. macOS (incl. 15 Sequoia and 26 Tahoe): ScreenCaptureKit, excluding our windows, permissions

### Takeaway
Use **ScreenCaptureKit**: an `SCStream` with `SCContentFilter(display:excludingApplications:[ourApp] exceptingWindows:[])` or `excludingWindows:[overlay windows]`, `sourceRect` for region capture, and `minimumFrameInterval` for 2–20 fps. Use `SCContentFilter(desktopIndependentWindow:)` to capture only the game window. **Do not rely on `NSWindow.sharingType = .none`**. Apple says it only affects CGWindow-level APIs, and ScreenCaptureKit captures such windows anyway (macOS 15+). A non-picker app needs Screen Recording TCC permission. On Sequoia it also gets a recurring "Allow for one month" re-consent prompt. Rust: `screencapturekit` crate (v11.0.0, Sept 2026), or the generated `objc2-screen-capture-kit`.

### Cited Findings
**APIs and availability** (from Apple docs JSON `introducedAt`)
- `SCContentFilter` initializers: `init(desktopIndependentWindow:)` captures one window only. `init(display:including:)` captures only given windows. `init(display:excludingWindows:)` captures a display minus specific windows. `init(display:excludingApplications:exceptingWindows:)` captures a display minus whole apps. The filter also exposes `contentRect` (points) and `pointPixelScale`. Available since macOS 12.3. — [Apple: SCContentFilter](https://developer.apple.com/documentation/screencapturekit/sccontentfilter)
- `SCStreamConfiguration.sourceRect`: "If you don't specify a source rectangle to capture, the system captures the entire display. The system doesn't reference this value when you capture a single window." — [Apple: sourceRect](https://developer.apple.com/documentation/screencapturekit/scstreamconfiguration/sourcerect)
- `minimumFrameInterval` is "the desired minimum time between frame updates… Use this value to throttle the rate at which you receive updates". The default is the maximum supported frame rate. — [Apple: minimumFrameInterval](https://developer.apple.com/documentation/screencapturekit/scstreamconfiguration/minimumframeinterval)
- `queueDepth` defaults to its minimum of 3 frames. "Don't exceed a queue depth of eight frames." — [Apple: queueDepth](https://developer.apple.com/documentation/screencapturekit/scstreamconfiguration/queuedepth)
- `captureDynamicRange` (HDR capture) is macOS 15.0+. `showMouseClicks` is 15.0+. `includeChildWindows` is 14.2+. `showsCursor`, `captureResolution`, `width`/`height`, and `scalesToFit` exist from 12.3. — [Apple: captureDynamicRange](https://developer.apple.com/documentation/screencapturekit/scstreamconfiguration/capturedynamicrange), [includeChildWindows](https://developer.apple.com/documentation/screencapturekit/scstreamconfiguration/includechildwindows), [showMouseClicks](https://developer.apple.com/documentation/screencapturekit/scstreamconfiguration/showmouseclicks), [SCStreamConfiguration](https://developer.apple.com/documentation/screencapturekit/scstreamconfiguration)
- `SCScreenshotManager` (single-shot) dates from macOS 14.0: `captureImage(contentFilter:configuration:)` and `captureSampleBuffer(...)`. `captureImage(in: CGRect)` is macOS **15.2**. `SCScreenshotConfiguration` / `SCScreenshotOutput` (`captureScreenshot(...)`) are macOS **26.0** additions. — [Apple: SCScreenshotManager](https://developer.apple.com/documentation/screencapturekit/scscreenshotmanager), [captureImage(in:)](https://developer.apple.com/documentation/screencapturekit/scscreenshotmanager/captureimage(in:completionhandler:)), [SCScreenshotConfiguration](https://developer.apple.com/documentation/screencapturekit/scscreenshotconfiguration), [SCScreenshotOutput](https://developer.apple.com/documentation/screencapturekit/scscreenshotoutput)
- `SCContentSharingPicker` (system picker; Apple says "Avoid creating your own sharing picker") is macOS 14.0+. Its configuration supports allowed modes and excluded bundle IDs/window IDs. — [Apple: SCContentSharingPicker](https://developer.apple.com/documentation/screencapturekit/sccontentsharingpicker)
- Per-frame metadata (`SCStreamFrameInfo`, 12.3+): `status`, `displayTime`, `scaleFactor`, `contentScale`, `contentRect`, `boundingRect`, `screenRect`, `dirtyRects`. — [Apple: SCStreamFrameInfo](https://developer.apple.com/documentation/screencapturekit/scstreamframeinfo)

**sharingType / content protection is not an exclusion mechanism**
- Apple DTS (Kevin Elliott, July 2024): `kCGWindowSharingState`/sharingType "only affects behavior at the CGWindow level". It makes `CGWindowListCreateImage` composite black or fail. Screen recorders "operate below the window level", and Apple doesn't "know of any (good) way that an app can prevent its content from being captured". — [Apple Dev Forums 760234](https://developer.apple.com/forums/thread/760234)
- Electron docs: `setContentProtection` sets `NSWindowSharingNone`, but "newer macOS applications using ScreenCaptureKit may still capture your window despite protection being enabled, due to an intentional macOS change." — [Electron BrowserWindow docs](https://www.electronjs.org/docs/latest/api/browser-window)
- Forum report (Nov 2025, FB21115847): QuickTime, which uses SCK, captures `NSWindowSharingNone` windows immediately. Apple's sample app hides them inconsistently. DTS said the issue needs investigation. — [Apple Dev Forums 808016](https://developer.apple.com/forums/thread/808016)

**Permissions / TCC / Sequoia & Tahoe**
- `CGPreflightScreenCaptureAccess()` / `CGRequestScreenCaptureAccess()` exist from macOS 10.15. — [Apple: CGRequestScreenCaptureAccess](https://developer.apple.com/documentation/coregraphics/cgrequestscreencaptureaccess())
- screencapturekit-rs states that the app needs Screen Recording TCC permission and `NSScreenCaptureUsageDescription` in Info.plist. — [screencapturekit-rs README](https://github.com/doom-fish/screencapturekit-rs)
- macOS Sequoia (15) prompt: "[App] is requesting to bypass the system private window picker and directly access your screen and audio…" with "Allow For One Month". Apple moved from the weekly cadence in the betas to monthly, and it no longer prompts on each reboot. — [9to5Mac](https://9to5mac.com/2024/08/14/macos-sequoia-screen-recording-prompt-monthly/), [Macworld](https://www.macworld.com/article/2429205/macos-sequoia-requires-regular-permission-checks-when-using-certain-apps.html)
- **Persistent Content Capture entitlement** (`com.apple.developer.persistent-content-capture`, macOS 14.4+) is "for VNC apps [that need] persistent access to screen capture". It requires applying to Apple through a request form. — [Apple: Persistent Content Capture entitlement](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.developer.persistent-content-capture)
- macOS 26.1: plain non-bundled executables that request screen recording are prompted and can capture, but do not appear in System Settings → Screen & System Audio Recording. When launched from a terminal or IDE, the parent app appears instead. This is a forum report seen in a search summary, not fetched. — [Apple Dev Forums 807323](https://developer.apple.com/forums/thread/807323)
- OBS KB: on macOS, Window Capture "is not as performant as on other platforms", and the legacy window capture is deprecated on macOS 13+. — [OBS KB](https://obsproject.com/kb/window-capture-sources)

**Rust crates (macOS)**
- `screencapturekit` (doom-fish/screencapturekit-rs) 11.0.0, crates.io updated 2026-09-24, ~1.76M recent downloads. Features: SCStream builder, `SCScreenshotManager` (14+), `SCContentFilter` with window exclusion, `SCContentSharingPicker`, a runtime-agnostic async API, **zero-copy IOSurface access to Metal/wgpu**, and version-gated features for 14/15/26. Minimum macOS 13. Apache-2.0/MIT. — [GitHub](https://github.com/doom-fish/screencapturekit-rs), [crates.io](https://crates.io/crates/screencapturekit)
- `objc2-screen-capture-kit` 0.3.2 (updated 2025-10-04) is the auto-generated binding from the objc2 project. — [crates.io](https://crates.io/crates/objc2-screen-capture-kit)
- `xcap` on macOS uses `CGWindowListCreateImage` for screenshots and `AVCaptureScreenInput`-style AVCapture for recording, i.e. **legacy APIs, not SCK**. — [xcap src/macos](https://github.com/nashaofu/xcap/tree/master/src/macos)

### Inferences
- **Recommended macOS pipeline:**
  - Get `SCShareableContent`.
  - Find our own `SCRunningApplication` by bundle ID/PID and build `SCContentFilter(display:, excludingApplications: [self], exceptingWindows: [])`. With this, every current *and future* overlay window of our app is removed from the composited capture, and the pixels underneath show through.
  - Set `sourceRect` to the user region (in points), `width`/`height` to the region in pixels (× `pointPixelScale`), `minimumFrameInterval = 1/fps`, `queueDepth = 3`, and `showsCursor = false`.
  - For game-window mode, use `desktopIndependentWindow:`. `sourceRect` is ignored there, so crop on the GPU from the IOSurface.
- Skip OCR when `SCStreamFrameInfo.status != .complete` (`.idle` = "didn't generate a new frame because the display didn't change"). Use `dirtyRects` to decide whether the ROI changed. Apple's doc: [SCFrameStatus.idle](https://developer.apple.com/documentation/screencapturekit/scframestatus/idle), [dirtyRects](https://developer.apple.com/documentation/screencapturekit/scstreamframeinfo/dirtyrects) ("a union of the rectangles redrawn and moved").
- Using `SCContentSharingPicker` instead of direct `SCShareableContent` enumeration is the path Apple's Sequoia prompt wording contrasts with ("bypass the system private window picker"). It would likely avoid the monthly nag, but a picker is per-session UX. A translator that runs continuously is better served by accepting the monthly prompt.
- **HiDPI:** filters and rects are in **points**, buffers in **pixels**. Overlay geometry (AppKit points, origin bottom-left) must be converted with `pointPixelScale` and flipped when masking or mapping OCR boxes.
- **App Sandbox:** SCK is a public framework and should work in sandboxed apps with TCC consent, but this was not confirmed in this session (see Gaps).

### Gaps
- No primary source found for **macOS 26 Tahoe-specific permission changes**: whether the monthly re-prompt cadence changed, or how the menu-bar "screen recording" privacy indicator behaves for SCK apps. The web search budget was exhausted. Check WWDC25 sessions and Tahoe release notes.
- App Sandbox / Mac App Store compatibility of continuous SCK capture was not verified.
- Whether `SCContentSharingPicker`-based capture is exempt from the Sequoia monthly prompt is inferred from the prompt wording, not documented.
- Latency/CPU numbers for SCStream vs SCScreenshotManager at low fps were not found.
- Exact status of `CGWindowListCreateImage` in the macOS 15/26 SDKs (deprecated vs obsoleted) could not be fetched from Apple docs.

---

## 3. Linux X11: XShm / XGetImage / XComposite, and excluding our window

### Takeaway
On X11, use **XShm** (`xcb_shm_get_image`) on the root window for region/monitor capture. Use **XComposite** (`NameWindowPixmap` + texture-from-pixmap) to capture just the game window. Window capture naturally excludes our overlay. Root-window capture always includes it, since X11 has no exclusion API, so use masking or hide-for-one-frame (section 6). Plain `XGetImage` sends every pixel through the X socket and should be avoided at 20 Hz.

### Cited Findings
- OBS's X11 screen capture (`xshm-input.c`) uses XCB with the SHM extension, plus XRandR/Xinerama to find per-monitor geometry and xcursor to composite the cursor. — [OBS plugins/linux-capture/xshm-input.c](https://github.com/obsproject/obs-studio/blob/master/plugins/linux-capture/xshm-input.c)
- OBS's X11 window capture (`xcomposite-input.c`) calls `xcb_composite_redirect_window(conn, win, XCB_COMPOSITE_REDIRECT_AUTOMATIC)`, then `xcb_composite_name_window_pixmap`, then `gs_texture_create_from_pixmap` (GLX/EGL texture-from-pixmap, GPU-side). — [OBS plugins/linux-capture/xcomposite-input.c](https://github.com/obsproject/obs-studio/blob/master/plugins/linux-capture/xcomposite-input.c)
- `xcap`'s X11 backend uses plain `xcb` `get_image`, with no SHM found in the source. — [xcap src/linux/xorg_capture.rs](https://github.com/nashaofu/xcap/blob/master/src/linux/xorg_capture.rs), [xcap Cargo.toml](https://github.com/nashaofu/xcap/blob/master/Cargo.toml)
- `x11rb` 0.14.0 (updated 2026-07-16) is the maintained pure-Rust XCB binding. — [crates.io x11rb](https://crates.io/crates/x11rb)

### Inferences
- XShm avoids the socket copy, but the read is still a CPU-side copy from the X server's framebuffer. Capturing only the selected rect keeps it cheap: a 1920×300 strip is about 2.3 MB/frame.
- XComposite window capture works while the game is occluded, including by our overlay. With a GL import it is zero-copy. Caveat: redirecting a fullscreen game window forces it out of the compositor's unredirect/flip path, which can cost the game some performance and add latency.
- **Excluding our overlay on X11:** there is no display-affinity equivalent. Options:
  1. Capture the game window via XComposite. This is preferred.
  2. Mask known overlay rects.
  3. Place the overlay outside the OCR region.
  4. Unmap the overlay for one capture, which costs about 1–2 frames of flicker.
- Under XWayland (e.g., X11 games on Wayland desktops), X11 root capture shows only X11 clients, not Wayland windows. Use the Wayland paths there.

### Gaps
- No benchmark source found for XShm vs XGetImage vs XComposite throughput. Measure ourselves.

---

## 4. Linux Wayland: portal ScreenCast + PipeWire, persistence, wlr/ext capture protocols, compositor support, per-window exclusion

### Takeaway
The only universal path is **xdg-desktop-portal ScreenCast → PipeWire**. Use `persist_mode=2` + `restore_token` to avoid repeated dialogs. GNOME, KDE, COSMIC, and Hyprland backends implement persistence. xdg-desktop-portal-wlr persists **only if `XDPW_PERSIST_MODE` is set**. Prefer **WINDOW** source type (capture the game window): it excludes our overlay on every compositor. For monitor streams, our overlay *will* appear unless the compositor has an exclusion feature:
- KDE Plasma 6.6+ has `excludeFromCapture`, which makes the window invisible.
- niri `block-out-from` and Hyprland `noscreenshare` replace the window with a **black rectangle**, which is useless for OCR under the overlay.

Direct protocols are **ext-image-copy-capture-v1** (Sway 1.11, river, COSMIC, labwc, Jay, Mir, phoc, Treeland) and the deprecated **wlr-screencopy-v1** (Hyprland, niri, Sway, Wayfire, etc.). Neither is on GNOME/KWin/gamescope.

### Cited Findings
**Portal ScreenCast**
- `SelectSources` options: `types` bitmask (MONITOR=1, WINDOW=2, VIRTUAL=4), `multiple`, `cursor_mode` (Hidden=1, Embedded=2, Metadata=4), `restore_token` (single-use), and `persist_mode` (0 none, 1 while app runs, 2 until revoked). restore_token/persist_mode were "added in version 4 of this interface". `Start` returns `streams` (PipeWire node id + properties: `position`, `size`, `source_type`, `mapping_id`, and `pipewire-serial` since v6) plus a **new** `restore_token`. `OpenPipeWireRemote` returns the PipeWire fd. — [xdg-desktop-portal ScreenCast docs](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html)
- Mechanism (GNOME portal author): after the user selects a source, "the portal will give the app what I called a restore token". The initial GNOME UI was a "Remember this decision" checkbox (Nov 2021). — [feaneron.com: Adventures with portals](https://feaneron.com/2021/11/13/adventures-with-portals/)
- **xdg-desktop-portal-kde** reads `persist_mode`/`restore_data` and stores window restore info as appId + title. It re-matches windows by appId plus Levenshtein title distance. Restore happens only when the user ticks "allow restore" (`allowRestore`). — [xdg-desktop-portal-kde src/screencast.cpp](https://invent.kde.org/plasma/xdg-desktop-portal-kde/-/blob/master/src/screencast.cpp)
- **xdg-desktop-portal-cosmic** implements `persist_mode` and `restore_data` (`PersistedCaptureSources` of outputs + toplevels, `cosmic_v1` format). — [xdg-desktop-portal-cosmic src/screencast.rs](https://github.com/pop-os/xdg-desktop-portal-cosmic/blob/master/src/screencast.rs)
- **xdg-desktop-portal-wlr** (latest tag v0.8.4; master is 0.9.0-dev) accepts `restore_data`. When a chooser is used, `persist_mode` is forced to NONE unless the env var `XDPW_PERSIST_MODE` is "transient" or "permanent" (`//TODO: Chooser option to confirm the persist mode`). Its source tree contains both `wlr_screencopy.c` and `ext_image_copy.c` backends. — [xdpw src/screencast/screencast.c](https://github.com/emersion/xdg-desktop-portal-wlr/blob/master/src/screencast/screencast.c), [xdpw src/screencast/](https://github.com/emersion/xdg-desktop-portal-wlr/tree/master/src/screencast)
- **xdg-desktop-portal-hyprland** has an `allow_token_by_default` option (screencopy category, `~/.config/hypr/xdph.conf`) that pre-ticks "Allow restore token". — [Hyprland wiki: xdg-desktop-portal-hyprland](https://wiki.hypr.land/hypr-ecosystem/user/xdg-desktop-portal-hyprland/) (via search summary)
- OBS's PipeWire plugin stores the `restore_token` from the Start response. It imports DMA-BUF frames with negotiated modifiers (`gs_texture_create_from_dmabuf`) with MemFd/SHM fallback, and reads `SPA_META_Cursor` metadata. — [OBS linux-pipewire/pipewire.c](https://github.com/obsproject/obs-studio/blob/master/plugins/linux-pipewire/pipewire.c), [screencast-portal.c](https://github.com/obsproject/obs-studio/blob/master/plugins/linux-pipewire/screencast-portal.c)

**Buffers and damage in PipeWire streams**
- KWin's screencast stream offers DMA-BUF when modifiers negotiate (with explicit-sync syncobj support) and otherwise MemFd. It advertises **`SPA_META_VideoDamage`** with up to 16 damage regions. — [KWin src/plugins/screencast/screencaststream.cpp](https://invent.kde.org/plasma/kwin/-/blob/master/src/plugins/screencast/screencaststream.cpp)
- xdg-desktop-portal-wlr negotiates DMA-BUF with modifiers, falls back to SHM, and fills `SPA_META_VideoDamage`. — [xdpw pipewire_screencast.c](https://github.com/emersion/xdg-desktop-portal-wlr/blob/master/src/screencast/pipewire_screencast.c)

**Direct Wayland capture protocols and compositor support** (wayland.app tables, versions as listed there on 2026-10-08)
- **ext-image-copy-capture-v1**: capture sessions with buffer constraints, **SHM and DMA-BUF** (device + modifiers), **damage reporting**, and separate cursor sessions. Supported: COSMIC 1.0.0~beta.8, Jay 1.14, Labwc 0.20.2, Mir 2.26, phoc 0.55, river 0.4.8, Sway 1.11, Treeland 0.8. **Not** supported: Cage 0.3, gamescope 3.15.14, Hyprland 0.52.1, KWin 6.7, Louvre 2.14.1, Muffin 6.7.4, Mutter 51, niri 26.04, Wayfire 0.9, Weston 15.0.1. — [wayland.app ext-image-copy-capture-v1](https://wayland.app/protocols/ext-image-copy-capture-v1)
- **ext-image-capture-source-v1** sources:
  - Output sources: COSMIC, Jay, Labwc, Louvre, river, Treeland.
  - Foreign-toplevel (window) sources: COSMIC, Jay, Labwc, Louvre, Mir, phoc, river, Sway 1.11, Treeland.
  - Neither: Hyprland, KWin, Mutter, niri, gamescope.
  - Toplevel sources take an `ext_foreign_toplevel_handle_v1`, i.e. a window can be captured on its own.
  — [wayland.app ext-image-capture-source-v1](https://wayland.app/protocols/ext-image-capture-source-v1)
- **wlr-screencopy-unstable-v1** is "deprecated and not intended for production use. The ext-image-copy-capture-v1 protocol should be used instead". It has `copy_with_damage` (v2+), DMA-BUF (v3), and `capture_output_region` in output logical coordinates. Supported (v3): Cage, Hyprland 0.52.1, Jay, Labwc, Louvre, Mir, niri 26.04, phoc, river, Sway 1.11, Treeland, Wayfire. Not supported: COSMIC, gamescope, KWin, Muffin, Mutter, Weston. — [wayland.app wlr-screencopy-unstable-v1](https://wayland.app/protocols/wlr-screencopy-unstable-v1)
- KWin's own `zkde_screencast_unstable_v1` is in KWin's **restricted interfaces** list, so ordinary clients can't bind it without being whitelisted. — [KWin src/wayland_server.cpp](https://github.com/KDE/kwin/blob/master/src/wayland_server.cpp)

**Per-window exclusion features on compositors**
- **KDE Plasma 6.6+**: windows can be marked "Hide from ScreenCast". They are "invisible during screencast", and transient popups are excluded recursively. It is available from the titlebar menu, the task manager, and **window rules**, and applies to screencasts, not screenshots. KWin exposes it as the scriptable `Window::excludeFromCapture` property and the `excludefromcapture` rule. — [KWin MR 8442](https://invent.kde.org/plasma/kwin/-/merge_requests/8442), [ostechnix](https://ostechnix.com/exclude-certain-windows-from-screen-recording-in-plasma-6-6/), [KWin src/window.h](https://github.com/KDE/kwin/blob/master/src/window.h), [KWin src/rules.h](https://github.com/KDE/kwin/blob/master/src/rules.h)
- **niri**: the window/layer rule `block-out-from "screencast"` or `"screen-capture"` replaces the window with "solid black rectangles". "screencast" covers xdg-desktop-portal screencasts only, and "screen-capture" also covers third-party screenshot tools. **Layer rules support it**, which matters for layer-shell overlays. — [niri wiki: Window Rules](https://github.com/YaLTeR/niri/wiki/Configuration:-Window-Rules)
- **Hyprland ≥ 0.50.0**: `windowrulev2 = noscreenshare, class:…` makes Hyprland "draw a black rectangle instead of window content". — [dev.to: Privacy screen share in Hyprland](https://dev.to/alchemmist/privacy-screen-share-in-hyprland-450k)

**Rust crates (Wayland)**
- `ashpd` 0.13.13 (updated 2026-07-17, ~6M recent downloads) provides portal bindings with `screencast`, `screenshot`, and `pipewire` features. xcap uses it. — [crates.io ashpd](https://crates.io/crates/ashpd), [xcap Cargo.toml](https://github.com/nashaofu/xcap/blob/master/Cargo.toml)
- `pipewire` (pipewire-rs) 0.10.1 (updated 2026-08-19). — [crates.io pipewire](https://crates.io/crates/pipewire)
- `libwayshot` 0.9.0 (updated 2026-08-04) supports **both** `zwlr_screencopy` and **ext-image-copy-capture with ext-foreign-toplevel window sources**, with an optional `dmabuf` feature. — [libwayshot src/lib.rs](https://github.com/waycrate/wayshot/blob/main/libwayshot/src/lib.rs), [crates.io libwayshot](https://crates.io/crates/libwayshot)
- `wayland-protocols` 0.32.13 (2026-06-19) includes the ext image-copy-capture/foreign-toplevel bindings used by libwayshot. `smithay-client-toolkit` is at 0.21.1 (2026-07-23). — [crates.io wayland-protocols](https://crates.io/crates/wayland-protocols), [crates.io smithay-client-toolkit](https://crates.io/crates/smithay-client-toolkit)
- **xcap on Wayland**: screenshots go through a fallback chain. It tries `org.gnome.Shell.Screenshot.ScreenshotArea` over D-Bus, then the portal **Screenshot** (`interactive(false)`, which returns a file URI that xcap reads back), then wlroots screencopy via its fork `libwayshot-xcap`. Recording uses portal ScreenCast + PipeWire. The README marks Wayland as "available, but not fully supported in some special scenarios". — [xcap src/linux/wayland_capture.rs](https://github.com/nashaofu/xcap/blob/master/src/linux/wayland_capture.rs), [xcap README](https://github.com/nashaofu/xcap)

### Inferences
- **The portal Screenshot API is the wrong tool for 2–20 Hz.** Each call is a D-Bus round-trip plus, on some backends, a dialog or flash, and results come back as a **PNG file URI** to decode. Use a long-lived ScreenCast stream and pull frames at our own rate (drop extras), or use ext-image-copy-capture frames on demand where available.
- **Recommended Wayland strategy:**
  1. Ask the portal for `types = WINDOW | MONITOR` with `persist_mode=2` and store the restore token. **The token is single-use: always save the new one returned by each `Start`.**
  2. If the user picks the game window, our overlay is automatically excluded. Portal window streams are rendered from the window's own surfaces on GNOME, KDE, COSMIC, and Hyprland.
  3. For monitor/region mode, compute the crop from the stream `position`/`size` (logical coordinates) and buffer size (physical pixels; fractional scaling!).
  4. Handle the overlay per compositor. On KDE 6.6+, set `excludeFromCapture` on our window: by window rule, or possibly by loading a KWin script over D-Bus. That last part is unverified. Elsewhere, use masking (section 6).
- On wlroots compositors with ext-image-copy-capture (Sway 1.11+, river, labwc), a native client can capture a **toplevel directly with no portal dialog** and get damage events. It is the lowest-overhead path but non-portable. Hyprland and niri still offer only wlr-screencopy as of the wayland.app snapshot, which is output/region-only, so the overlay is included.
- Layer-shell overlays are part of the composed output and will appear in monitor streams and screencopy, except where the compositor supports exclusion. niri's layer-rule black-out exists, but black-out still hides the text underneath.
- DMA-BUF import (EGL/Vulkan) plus a GPU crop/downscale before readback is the cheap path. SHM/MemFd streams cost a full-frame CPU copy per frame, so throttle with `SPA_FORMAT_VIDEO_maxFramerate` / simply don't dequeue.

### Gaps
- Could not verify directly which GNOME release shipped portal persistence (commonly cited as GNOME 42 / xdg-desktop-portal 1.12), or whether **Mutter's** PipeWire streams carry `SPA_META_VideoDamage`. gitlab.gnome.org blocked automated fetches.
- Hyprland ≥ 0.53 and niri > 26.04 support for ext-image-copy-capture could not be checked. wayland.app's snapshot lists Hyprland 0.52.1 and niri 26.04 as not supporting it, and the web-search budget was exhausted.
- Whether KWin's `excludeFromCapture` can be set programmatically by an ordinary app (KWin script via D-Bus `org.kde.kwin.Scripting`) needs a hands-on test. Also unverified: whether excluded windows are omitted (content underneath visible) rather than blacked out. "Invisible" suggests omitted.
- Whether `noscreenshare` (Hyprland) applies to layer-shell surfaces is not documented in the sources fetched.
- COSMIC's portal UI for "allow restore" was not inspected.

---

## 5. gamescope (SteamOS / Playtron OS / handheld sessions)

### Takeaway
gamescope exposes **one PipeWire `Video/Source` node named "gamescope"**. It paints the **focused game window** (+ override/underlay/decoration windows) and, unless a specific appid is requested, the **Steam overlay**. It does **not** paint "external overlay" windows (`GAMESCOPE_EXTERNAL_OVERLAY`, i.e. mangoapp) or notifications. A translator overlay that marks its X11 window with `GAMESCOPE_EXTERNAL_OVERLAY=1` is shown on screen but excluded from the PipeWire capture. Caveat: gamescope shows only **one** external overlay at a time, the one with highest opacity, so it will compete with mangoapp. gamescope implements neither wlr-screencopy nor ext-image-copy-capture.

### Cited Findings
- `pipewire.cpp`: `pw_stream_new(core, "gamescope", … PW_KEY_MEDIA_CLASS "Video/Source")`. Formats are **BGRx and NV12**. Buffers are **DMA-BUF (LINEAR modifier) or MemFd/SHM**. The stream size follows the output, with optional requested-size scaling. A custom `SPA_FORMAT_VIDEO_gamescope_focus_appid` format property lets a consumer request a specific app. The node id is logged as "stream available on node ID: %u". — [gamescope src/pipewire.cpp](https://github.com/ValveSoftware/gamescope/blob/master/src/pipewire.cpp)
- The node id is advertised to privileged clients through the private `gamescope_pipewire` Wayland protocol (`stream_node(node_id)` event: "a PipeWire stream node identifier suitable for capturing the main output"). The protocol says "Regular Wayland clients must not use it." — [gamescope protocol/gamescope-pipewire.xml](https://github.com/ValveSoftware/gamescope/blob/master/protocol/gamescope-pipewire.xml)
- `paint_pipewire()` in `steamcompmgr.cpp`:
  - It runs on vblank only while a consumer is streaming.
  - If the consumer set `focus_appid`, gamescope re-picks focus for that appid. Otherwise it uses the current focus.
  - It **skips the frame entirely when commit IDs of focus/override/underlay/decoration windows are unchanged**.
  - It paints focus window, override underlays, override window, and decoration windows. It adds `pFocus->overlayWindow` (the Steam overlay, `STEAM_OVERLAY` atom) **only when no focus_appid was requested**.
  - `externalOverlayWindow` and `notificationWindow` are **not** painted.
  - It applies "screenshot-style color management" (Gamma 2.2 output, screenshot LUTs).
  — [gamescope src/steamcompmgr.cpp](https://github.com/ValveSoftware/gamescope/blob/master/src/steamcompmgr.cpp)
- The on-screen path (`paint_all`) does paint the external overlay (`cv_paint_external_overlay_plane`) and the Steam overlay plane. — [steamcompmgr.cpp](https://github.com/ValveSoftware/gamescope/blob/master/src/steamcompmgr.cpp)
- External overlay selection: windows with X11 property `GAMESCOPE_EXTERNAL_OVERLAY` (and optional `GAMESCOPE_MANGOAPP_MSG_TYPE`) are candidates. Per X context, gamescope keeps **a single `externalOverlayWindow`**, the candidate with the highest opacity (`w->opacity > maxOpacityExternal`). External overlays have their appID cleared. — [steamcompmgr.cpp](https://github.com/ValveSoftware/gamescope/blob/master/src/steamcompmgr.cpp)
- mangoapp sets `GAMESCOPE_EXTERNAL_OVERLAY` (and `GAMESCOPE_MANGOAPP_MSG_TYPE`) on its GLFW/X11 window with `XChangeProperty`. — [MangoHud src/app/main.cpp](https://github.com/flightlessmango/MangoHud/blob/master/src/app/main.cpp)
- mangoapp is "a transparent background OpenGL application with a built-in MangoHud designed to be run inside a gamescope instance which will display mangoapp on top of gamescope's output". — [mangoapp(1) man page](https://man.archlinux.org/man/mangoapp.1.en.txt)
- `gamescope_control` (v3+) offers `take_screenshot(path, type, flags)` with types `base_plane_only` ("just the game w/ no display color mgmt"), `all_real_layers` ("game + overlays"), `full_composition`, and `screen_buffer`. In code, base-plane-only truncates all layers at zpos ≥ the external-overlay z position. The result is written to a file (`.png`, `.avif` for HDR, NV12). — [gamescope protocol/gamescope-control.xml](https://github.com/ValveSoftware/gamescope/blob/master/protocol/gamescope-control.xml), [steamcompmgr.cpp](https://github.com/ValveSoftware/gamescope/blob/master/src/steamcompmgr.cpp)
- gamescope supports neither ext-image-copy-capture nor wlr-screencopy (wayland.app lists GameScope 3.15.14 ✗ for both). The latest gamescope tag found via git is 3.16.31. — [wayland.app ext-image-copy-capture](https://wayland.app/protocols/ext-image-copy-capture-v1), [wayland.app wlr-screencopy](https://wayland.app/protocols/wlr-screencopy-unstable-v1), [gamescope repo](https://github.com/ValveSoftware/gamescope)

### Inferences
- **Recommended gamescope path:** connect to the PipeWire node `node.name == "gamescope"`, `media.class == Video/Source`, found through the PipeWire registry with `pipewire-rs`. No portal is needed inside a gamescope session, though Flatpak sandboxing may restrict PipeWire access. Optionally set `gamescope_focus_appid` to lock onto the game and also drop the Steam overlay. Import the DMA-BUF and crop on the GPU. Frames arrive only when the game commits, which acts as built-in change detection at commit granularity.
- **Overlay coexistence:** with `GAMESCOPE_EXTERNAL_OVERLAY`, our overlay is excluded from the stream automatically. But if mangoapp (performance HUD) is also running, only one external overlay is shown. The other option is to run as the focused app or to integrate into Steam's overlay, both of which are worse. Playtron OS may control its own overlay stack. Coordinate with that team on a dedicated overlay slot or a gamescope patch allowing multiple external overlays.
- A gamescope screenshot of type `base_plane_only` is a file-based fallback, too slow for 20 Hz but fine for ~1–2 Hz. Binding `gamescope_control` may be restricted like the pipewire protocol.
- The stream is SDR (Gamma 2.2 with screenshot LUTs) even for HDR games, which is good for OCR.

### Gaps
- Whether a non-Steam client may bind `gamescope_control` / `gamescope_pipewire` in SteamOS Game Mode (security policy) was not verified.
- Whether multiple simultaneous consumers of the gamescope PipeWire node are supported (e.g., Steam Game Recording + our app) was not verified. The code uses a single `s_PipewireFocus` / single requested appid.
- How Steam's own Game Recording consumes the node (vs. its own path) was not confirmed from Valve sources.

---

## 6. If the overlay can't be excluded: robust workarounds

### Takeaway
In order of preference:
1. **Window-only capture of the game.** WGC `CreateForWindow`, SCK `desktopIndependentWindow`, portal WINDOW source, ext-image-capture-source toplevel, XComposite, or the gamescope node with focus_appid.
2. **OS-level exclusion** of our overlay: WDA_EXCLUDEFROMCAPTURE, SCContentFilter exclusion, KDE excludeFromCapture, gamescope external overlay.
3. **Geometry-aware masking with a "last clean pixels" cache.**
4. **Brief hide-and-capture**, the last resort.

Black-box exclusion (niri/Hyprland) only prevents self-OCR. It does not reveal the text underneath.

### Cited Findings
- WDA_EXCLUDEFROMCAPTURE removes the window "everywhere else" while keeping it on the monitor (Win10 2004+). On older Windows it degrades to WDA_MONITOR (black). — [MS Learn: SetWindowDisplayAffinity](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowdisplayaffinity)
- SCK filters can exclude whole apps or specific windows from a display capture. — [Apple: SCContentFilter](https://developer.apple.com/documentation/screencapturekit/sccontentfilter)
- KDE Plasma 6.6 "Hide from ScreenCast" makes windows invisible in screencasts. — [ostechnix](https://ostechnix.com/exclude-certain-windows-from-screen-recording-in-plasma-6-6/)
- niri and Hyprland exclusion draws solid black rectangles. — [niri wiki](https://github.com/YaLTeR/niri/wiki/Configuration:-Window-Rules), [dev.to Hyprland](https://dev.to/alchemmist/privacy-screen-share-in-hyprland-450k)
- gamescope's PipeWire stream omits external overlays. — [steamcompmgr.cpp paint_pipewire](https://github.com/ValveSoftware/gamescope/blob/master/src/steamcompmgr.cpp)
- Electron notes that WDA changes apply on the next DWM composition, not immediately. — [Electron docs](https://www.electronjs.org/docs/latest/api/browser-window)

### Inferences
- **Masking (works everywhere, zero OS support needed):** we know every overlay rect in screen coordinates.
  - Convert each rect to capture-buffer pixels: per-monitor scale, fractional scaling, and the macOS bottom-left origin.
  - Before OCR, (a) zero out or ignore those rects in the captured frame, and (b) **substitute the last "clean" pixels** for those rects. Clean pixels are captured just before the overlay appeared, or during a deliberate hide.
  - Since the overlay usually sits exactly on the source text, the OCR question becomes "did the text under my overlay change?" Answer it with:
    1. Dirty-region metadata intersecting the overlay rect.
    2. Pixels in a thin ring just outside the overlay changing.
    3. A periodic hide-and-recapture, e.g., every N seconds or when a dialog box is detected as dismissed.
- **Hide for one frame:** set overlay opacity to 0 or unmap it, wait for the compositor to present (≥1 vblank; on Windows the DWM cycle; on Wayland, wait for a frame callback or the next PipeWire buffer whose sequence is after the hide), capture, then restore. Costs visible flicker of ~16–50 ms. Acceptable only on demand, e.g., user hotkey "re-read".
- **Layout strategy:** render translations *beside* the source text (outside the OCR ROI), or make the overlay a side panel, when exclusion isn't available. Or capture only the ROI minus the overlay rect.
- **Feedback-loop guard:** keep a hash of our own rendered translation strings. If OCR output matches text we rendered, discard it. This is a cheap semantic safety net.

### Gaps
- No published measurements of the hide/capture/restore latency per compositor were found.

---

## 7. Change detection to avoid needless OCR

### Takeaway
Use OS-provided signals first: frame-arrival and damage metadata from WGC 24H2+ `DirtyRegions`, DDA dirty/move rects, SCK `SCFrameStatus.idle` and `dirtyRects`, PipeWire `SPA_META_VideoDamage` (KWin, xdpw), ext-image-copy-capture/wlr-screencopy damage, and gamescope's commit-based frame skipping. Intersect damage with the OCR ROI. Then confirm on the GPU or a tiny CPU thumbnail (downscale → grayscale → hash/diff) before running OCR.

### Cited Findings
- **Windows WGC:** `Direct3D11CaptureFrame.DirtyRegions` + `GraphicsCaptureSession.DirtyRegionMode` (ReportOnly / ReportAndRender), SDK 26100+. — [Direct3D11CaptureFrame](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.direct3d11captureframe), [GraphicsCaptureDirtyRegionMode](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturedirtyregionmode)
- **Windows DDA:** `GetFrameDirtyRects` + `GetFrameMoveRects`. Under load the rects may be coalesced and over-cover. — [MS Learn: Desktop Duplication API](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/desktop-dup-api)
- **macOS SCK:** `SCFrameStatus.idle` = "the system didn't generate a new frame because the display didn't change". `dirtyRects` = "a union of the rectangles redrawn and moved". — [SCFrameStatus.idle](https://developer.apple.com/documentation/screencapturekit/scframestatus/idle), [dirtyRects](https://developer.apple.com/documentation/screencapturekit/scstreamframeinfo/dirtyrects)
- **PipeWire:** KWin advertises `SPA_META_VideoDamage` (≤16 regions). xdg-desktop-portal-wlr fills `SPA_META_VideoDamage`. — [KWin screencaststream.cpp](https://invent.kde.org/plasma/kwin/-/blob/master/src/plugins/screencast/screencaststream.cpp), [xdpw pipewire_screencast.c](https://github.com/emersion/xdg-desktop-portal-wlr/blob/master/src/screencast/pipewire_screencast.c)
- **Wayland protocols:** ext-image-copy-capture reports per-frame damage, and the client can declare its buffer damage. wlr-screencopy v2+ has `copy_with_damage` ("waits until there is damage to copy") plus a `damage` event. — [wayland.app ext-image-copy-capture-v1](https://wayland.app/protocols/ext-image-copy-capture-v1), [wayland.app wlr-screencopy-unstable-v1](https://wayland.app/protocols/wlr-screencopy-unstable-v1)
- **gamescope:** no new PipeWire buffer is pushed if the focus/override/underlay/decoration commit IDs are unchanged. — [steamcompmgr.cpp paint_pipewire](https://github.com/ValveSoftware/gamescope/blob/master/src/steamcompmgr.cpp)

### Inferences
**Two-stage gate:**
- **Stage A (free):** check whether a frame arrived and whether any damage rect intersects the ROI. Treat no damage metadata as "possibly changed". Treat the cursor as noise: disable cursor capture everywhere (WGC `IsCursorCaptureEnabled=false`, SCK `showsCursor=false`, portal `cursor_mode=Hidden` or Metadata).
- **Stage B (cheap, ~0.1 ms):**
  - On GPU, downscale the ROI to e.g. 64×N grayscale (compute shader or mip), read back a few KB, and compare to the previous thumbnail with mean-abs-diff / SSIM-lite. Alternatively, compute a dHash/pHash and use the Hamming distance.
  - Trigger OCR only if the change exceeds a threshold *and* the frame has been stable for 1–2 samples. This is "settle" debounce: typewriter-style text animations in games otherwise cause repeated OCR.
- **Text-aware heuristics:**
  - Run OCR text-detection, not recognition, first.
  - Compare detected box layouts.
  - Recognize only boxes whose thumbnails changed.
  - Cache translations by normalized-text hash.
- Damage is coarse for games: a 3D game redraws every frame, so whole-window damage is constant. Stage B pixel diffing is therefore mandatory for game capture. Damage helps mostly for desktop apps and static menus.

### Gaps
- No primary benchmark sources were fetched for perceptual-hash vs SSIM costs or for the reliability of WGC DirtyRegions with games. These are engineering estimates.
- Mutter's damage metadata support is unverified (see section 4 Gaps).

---

## 8. Cross-platform Rust capture crates: maintenance, window capture, Wayland, region, exclusion (Oct 2026)

### Takeaway
No single crate covers our needs: low-fps streaming, window capture, Wayland portal persistence, gamescope, and exclusion. **xcap** (0.9.8, actively maintained) is good for one-shot screenshots on X11/Windows. On macOS it uses legacy CG APIs, and on Wayland screenshots it goes through file-based portal/GNOME D-Bus paths, so it is not suitable for 20 Hz. **scap** (WGC/SCK/PipeWire) has the right architecture, but its last crates.io release (0.1.0-beta.1) dates from Aug 2025. Recommended: a thin in-house abstraction over platform-specific crates:
- `windows-capture` (Windows)
- `screencapturekit` (macOS)
- `ashpd` + `pipewire` (portal), `libwayshot` / `wayland-protocols` (ext-image-copy-capture), `x11rb` (X11 SHM/Composite), and direct `pipewire` for gamescope (Linux)

### Cited Findings (crates.io metadata fetched 2026-10-08; "updated" = crates.io `updated_at`)
| Crate | Latest | Updated | Notes | Source |
|---|---|---|---|---|
| xcap | 0.9.8 | 2026-08-01 | Win (GDI+WGC), macOS (CGWindowListCreateImage / AVCapture), X11 (xcb get_image), Wayland (GNOME Shell D-Bus → portal Screenshot → wlr screencopy; recording via portal+PipeWire). README marks Wayland as "available, but not fully supported in some special scenarios" for screen/window capture; "Window Recording" is WIP on all platforms. ~1k stars | [GitHub](https://github.com/nashaofu/xcap), [crates.io](https://crates.io/crates/xcap), [wayland_capture.rs](https://github.com/nashaofu/xcap/blob/master/src/linux/wayland_capture.rs) |
| scap | 0.1.0-beta.1 | 2025-08-04 | WGC / ScreenCaptureKit / PipeWire. Window + display capture, `crop_area` region, `excluded_targets`, show_cursor/highlight, permission checks. ~642 stars. No crates.io release in 14 months | [GitHub](https://github.com/helmerapp/scap), [crates.io](https://crates.io/crates/scap) |
| windows-capture | 2.0.1 | 2026-08-08 | WGC + DXGI DDA; border/cursor/dirty-region/min-interval/secondary-window settings | [GitHub](https://github.com/NiiightmareXD/windows-capture), [crates.io](https://crates.io/crates/windows-capture) |
| screencapturekit | 11.0.0 | 2026-09-24 | Full SCK incl. macOS 14/15/26 features, IOSurface zero-copy, async | [GitHub](https://github.com/doom-fish/screencapturekit-rs), [crates.io](https://crates.io/crates/screencapturekit) |
| objc2-screen-capture-kit | 0.3.2 | 2025-10-04 | Generated raw bindings | [crates.io](https://crates.io/crates/objc2-screen-capture-kit) |
| ashpd | 0.13.13 | 2026-07-17 | Portal client (ScreenCast w/ persist/restore, Screenshot) | [crates.io](https://crates.io/crates/ashpd) |
| pipewire | 0.10.1 | 2026-08-19 | pipewire-rs | [crates.io](https://crates.io/crates/pipewire) |
| libwayshot | 0.9.0 | 2026-08-04 | wlr-screencopy + ext-image-copy-capture (incl. toplevel), optional dmabuf | [lib.rs source](https://github.com/waycrate/wayshot/blob/main/libwayshot/src/lib.rs), [crates.io](https://crates.io/crates/libwayshot) |
| wayland-protocols | 0.32.13 | 2026-06-19 | Bindings incl. ext image-copy-capture | [crates.io](https://crates.io/crates/wayland-protocols) |
| smithay-client-toolkit | 0.21.1 | 2026-07-23 | Wayland client toolkit | [crates.io](https://crates.io/crates/smithay-client-toolkit) |
| x11rb | 0.14.0 | 2026-07-16 | Pure-Rust XCB (shm, composite extensions) | [crates.io](https://crates.io/crates/x11rb) |
| screenshots (old xcap) | 0.8.10 | 2024-03-01 | Superseded by xcap | [crates.io](https://crates.io/crates/screenshots) |
| crabgrab | 0.4.0 | 2024-06-14 | Stale | [crates.io](https://crates.io/crates/crabgrab) |

### Inferences
**Exclusion support by crate:**
- None of the cross-platform crates call `SetWindowDisplayAffinity`, since that is the overlay's job. Our overlay code must do it.
- `scap`'s `excluded_targets` maps to SCK filter exclusion on macOS.
- `screencapturekit` exposes `excludingApplications`/`excludingWindows` directly.
- On Linux, exclusion is compositor policy, not crate-controlled. Only window-only capture or KWin/gamescope-specific mechanisms help.

**Suggested internal trait:** `CaptureSource { start(target: Window|Monitor|Region, fps), next_frame() -> GpuOrCpuFrame + damage + timestamp }`, with these backends:
- `WgcBackend` (+ `DdaBackend` for Win10 border-free monitor capture)
- `SckBackend`
- `PortalPipeWireBackend` (persisting tokens)
- `ExtImageCopyBackend` (wlroots-family, no dialog)
- `X11ShmBackend` / `X11CompositeBackend`
- `GamescopeNodeBackend`

Keep frames on the GPU (D3D11 texture / IOSurface / DMA-BUF) through crop + downscale + diff. Read back only the ROI that will go to OCR.

### Gaps
- GitHub API metadata (last commit dates, open issues) could not be fetched, because the requests were blocked or rate-limited. Maintenance status is inferred from crates.io publish dates. scap's repository activity after Aug 2025 is unknown.
- No independent benchmarks comparing these crates were found.
