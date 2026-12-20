# Phase 4: the AppKit overlay backend

`iwannaread overlay` on macOS runs on an AppKit backend inside the vendored iced_layershell, the way the Win32 backend does on Windows (ADR 0001 and 0002, [surface API](../surface-api.md) "Phase 4: what the AppKit backend must implement"). There is no winit anywhere in it. `iwannaread run` still refuses on macOS: wiring the pipeline is separate work.

**State:** works on a Mac (macOS 26.6, Apple M5, one built-in Retina screen): the overlay e2e passed 62 of 62 checks on 2026-12-20, with screenshots. Moving between screens of different backing scales, the cooperative hand-over of the activation and a second Mac model are not checked ("Not checked"). No ROADMAP item is ticked by this report.

## What is built

- `third_party/iced_layershell/src/appkit/` (patch `patches/exwlshelleventloop/0007-appkit-backend.patch`; `third_party/layershellev/README.iwannaread.md` "The seventh patch"):
  - `sys.rs`: the two classes. `IwrLayershellPanel` is an `NSPanel` (borderless, `.nonactivatingPanel` from creation, clear, no shadow, never hidden on deactivate) that is key-capable only for a sheet. `IwrLayershellView` is a flipped view that forwards the mouse, the scroll wheel, keys, modifier changes and backing-scale changes to a thread-local queue. It also holds the screens (named by display UUID, frames flipped against `NSScreen.screens[0]` into global top-left points, integer backing scale) and the wake-up event that other threads post.
  - `gpu.rs`: iced_wgpu on Metal through the view's `CAMetalLayer` (`opaque = false`, `contentsScale` set to the backing scale, an sRGB colour space), in the surface format iced_wgpu's own compositor would take (`Bgra8Unorm` while iced's `web-colors` feature is on), with `CompositeAlphaMode::PostMultiplied`. It refuses to start without it rather than fall back to tiny-skia (a black overlay).
  - `mod.rs`: the daemon loop, mirroring `win32/mod.rs`. It pumps `nextEventMatchingMask:untilDate:` with the next redraw as its deadline, and the runtime's actions arrive on a calloop channel. Surfaces are placed with the shared `x11/geometry.rs`.
- Levels: overlay 1000 (`.screenSaver`), input proxies 1001, sheets 1002. Collection behaviour `canJoinAllSpaces | canJoinAllApplications | fullScreenAuxiliary | stationary | ignoresCycle`; `orderFrontRegardless`.
- Click-through: the overlay panel has `ignoresMouseEvents = true`. The input region is one non-activating proxy panel per rectangle (no proxy when the region is empty, one over the whole surface for "everything"). It is never toggled from a timer (S6: that misrouted the first click).
- Keyboard: `None` gives `canBecomeKey = false`. `OnDemand` (the Settings sheet) makes the panel key-capable: it becomes key only when it is clicked. S6 measured that the click also activates our app ([S6 AppKit](../spikes/S6-appkit.md)), so the backend follows the Win32 rule. An `NSWorkspace` observer remembers the last few other apps that were active (never ours). When the sheet closes or hides while ours is active, the backend activates the newest one that still runs and is not hidden, and logs `appkit key status handed back` with `to_pid`, `accepted` and the frontmost pid. It uses `yieldActivationToApplication:` and then `activateFromApplication:options:`, naming our app as the source. This is the hand-over that cooperative activation (macOS 14 and later) honours. There, `activateWithOptions:` with `ActivateIgnoringOtherApps` is deprecated and its flag ignored, and it stays only as the fallback before macOS 14. `iwr_surface::AppKit::check` refuses `Exclusive`, and refuses `OnDemand` on an overlay surface (not a sheet), with the same error as Win32.
- Capture: every panel keeps `sharingType = .none` (`IWR_APPKIT_SHOW_IN_CAPTURE=1` keeps `.readOnly` for evidence runs). Measured on macOS 26.6, that kept the overlay out of `screencapture` and of another app's ScreenCaptureKit screenshot ("Capture" below). Apple documents it for CGWindowList captures only, and ScreenCaptureKit is reported to ignore it from macOS 15, so `iwr_surface::AppKit` still promises nothing: `NotExcluded`, in its capabilities and in `capture_exclusion`. iwannaread's own capture leaves our windows out with its ScreenCaptureKit content filter, which is the capture source's `excludes_overlays`, not the surface backend's.
- Outputs: every `NSScreen`, refreshed on `NSApplicationDidChangeScreenParametersNotification`. A surface with no named output goes on the active app's screen, as on layer-shell and Win32: the screen holding the centre of the frontmost other app's frontmost layer-0 window (`CGWindowListCopyWindowInfo`: owner pid, layer and bounds, which need no Screen Recording grant), else the first screen. Not `NSScreen.mainScreen`, which follows our own key window. The pointer is marked outside a surface when a drag ends outside every panel of it, and the screen observers are removed when the loop ends. When a panel's backing scale changes (`viewDidChangeBackingProperties`), the backend reconfigures the layer and the surface at the new scale.
- `crates/surface`: `AppKit` is available and implemented, and `layershell::host(AppKit)` selects `iced_layershell::Backend::AppKit`.

## Checked on Linux

```sh
nix develop -c cargo clippy --target aarch64-apple-darwin -p iced_layershell -p iwr-surface -- -D warnings
nix develop -c cargo clippy --target aarch64-apple-darwin -p iwr-surface --all-targets -- -D warnings
# the AGENTS.md gates: fmt, clippy, build, test, deny; and the .#windows workspace check
# 0007 reproduces the vendored tree: apply it to the base commit's copy and compare
git archive <base> third_party/iced_layershell | tar -x -C a && (cd a && git apply -p1 patches/…/0007-appkit-backend.patch)
git archive HEAD third_party/iced_layershell | tar -x -C b && diff -r a/third_party b/third_party
scripts/notices.sh --check; scripts/packaging/flatpak-sources-check.sh
```

`crates/app` cannot be cross-checked for macOS from Linux because its C dependencies need the macOS SDK. On the Mac (macOS 26.6, rustc 1.99.0; compile only, at da048c0a), through `scripts/mac/sync.sh run …`: `cargo build -p iwannaread`, `cargo build --release -p iwannaread` and `cargo clippy --workspace --all-targets -- -D warnings` all passed with no change to `crates/app`. The only warnings came from the vendored `third_party/iced_winit` (macOS stubs) and `ort-sys`'s build script. The backend's unit tests (`appkit::tests`: the modifier map, control characters, the level order) cannot run on Linux. iced_layershell's own test target does not build on any platform (its `src/user_interface/tests.rs` uses `iced`, which is not a dev-dependency), so those tests also wait for that to be fixed.

The gates ran again after the review fixes (see the commit that adds this line) and passed: fmt, clippy, build, `cargo test --workspace`, `cargo deny check`, and `cargo check --workspace --all-targets --target x86_64-pc-windows-gnu` in `.#windows`.

After merging `main` at 238a0670 they ran once more on the same code as the Mac run: fmt, clippy, build, deny and the `.#windows` check passed. `cargo test --workspace` first stopped at `iwr-pipeline`'s `a_name_plate_is_its_own_block_and_survives_a_dimmed_screen`, a 60 s wait that timed out at a load average of about 120; alone it passes in 9.6 s, and the whole suite with `--no-fail-fast` then gave 984 passed, 0 failed, 13 ignored. The notices, Flatpak source and patch checks passed, and so did `cargo clippy --workspace --all-targets -- -D warnings` on the Mac. The nested sway e2e below was also repeated on the merged build: 56 passed, 0 failed (its committed evidence is from the run before the merge).

### Linux: the nested overlay e2e

`scripts/e2e/overlay.sh sway 170 <out>` on this branch (built with `cargo build --workspace`; load average 97.07 126.20 117.24 at the start, on a shared machine): 56 passed, 0 failed, the same count as `main` in [the Win32 report's run](../phase3/win32-backend.md#linux-the-nested-overlay-e2e-on-this-branch-and-on-main). `main` was not built again for this run: its streamed-line screenshot from that report is pixel-identical to this run's (`magick compare -metric AE -fuzz 2%`: 0). Evidence: [`nested/`](../verification/phase4/appkit-backend/nested/).

## The Mac e2e

`scripts/mac/overlay-e2e.sh` starts `scripts/mac/overlay-e2e-scenario.sh` inside the S6 runner app (`spikes/appkit-overlay/harness/Runner.swift`, started with `open`, so its two grants apply), with the S6 test app as the game. Every click is guarded: the runner refuses a click unless the topmost window under the point is the expected test window.

```sh
IWR_MAC_HOST=user@host scripts/mac/sync.sh run build --release -p iwannaread
IWR_MAC_HOST=user@host scripts/mac/overlay-e2e.sh <name>   # refuses on a locked session
```

Characters are typed by `scripts/mac/type-keys.swift`, only while a test app is frontmost, from a private event source with no modifier flags. The S6 runner's own `keys` command uses the shared HID source: in one run three keyboard checks failed with the Fn flag set in that source, which fits typed characters arriving as Fn shortcuts. What had set the flag was not found; another test's injected events are one candidate.

It checks the following:

| Point | Checks |
|---|---|
| Opens over the game, takes nothing from it | backend `appkit`; one output per screen; the surface covers its screen; the game is still frontmost and kept its key window; level 1000, the collection behaviour, `ignoresMouseEvents`, never key (backend log); the window list shows the overlay at layer 1000 |
| Draws with per-pixel alpha | the game's exact colour beside the panel; a darker backplate |
| Click-through | a click on the panel body and on a transparent area reaches the game; keys reach the game; the overlay got no key; the window at the grip is the overlay's proxy panel |
| Input region and Arrange | the Reading region is one grip; a grip click enters Arrange without taking focus; the region then covers the surface; a drag moves the panel by (+180, −120) |
| The sheet | `ctl settings` opens it at level 1002 without taking focus; a click makes it key (who is frontmost then is recorded); its background is the theme's colour; typed keys do not reach the game; Escape closes it; afterwards the game's app is frontmost and ours is not active (and, when ours was active, the hand-back asked the game to activate and was accepted); keys reach the game again; the game lost the activation only between the click and the close |
| Hide and show | `ctl peek on` draws nothing, so the game shows at the panel; `peek off` brings the bar back. The window itself stays, as on every platform: the app does not use `HideWindow` |
| Full-screen game | the overlay stays on screen on the game's full-screen Space and draws over it |
| Capture | without the switch: `sharingType` 0 in the log and the window list; a legacy `screencapture` at the panel; a ScreenCaptureKit screenshot as another app would take it (`scripts/mac/sck-shot.swift`: a display filter that leaves no window out), recorded as `screencapturekit_sees_the_overlay`, with a control: the same tool does see the overlay when its sharing is on; `iwannaread probe` reports `not-excluded`; the window at the grip is still ours |
| Redaction | the scenario replaces display UUIDs with `display-1`, … and the home folder with `~` in every text file before it ends, and keeps only OS, model and resolution lines in `env.txt`; `overlay-e2e.sh` greys out the rounded corners of the game's window and of the sheet (the desktop shows there) and the strip above a full-screen game |
| Scale change | needs a second screen with another backing scale; the run records whether one is attached |

### Result (2026-12-20)

macOS 26.6 (25G72), Apple M5, one 1710×1107 pt screen at scale 2; release build of this branch merged with `main` at 238a0670: **62 checks, 0 failed**. Evidence: [`mac/`](../verification/phase4/appkit-backend/mac/) (`results.jsonl`, `run.log`, the overlay's and the game's logs).

| Screenshot | Proves |
|---|---|
| [00](../verification/phase4/appkit-backend/mac/00-game-only.png), [01](../verification/phase4/appkit-backend/mac/01-reading.png) | The bar over the game: Japanese speaker name, English line, a dark rounded backplate, the game's own blue everywhere else |
| [02](../verification/phase4/appkit-backend/mac/02-arrange.png), [03](../verification/phase4/appkit-backend/mac/03-dragged.png) | A click on the grip opens Arrange; a drag moves the bar by (+180, −120). The game's own counters show the 2 clicks that went through and no more |
| [04](../verification/phase4/appkit-backend/mac/04-settings.png) | The Settings sheet in the Midnight theme's colours |
| [05](../verification/phase4/appkit-backend/mac/05-hidden.png), [06](../verification/phase4/appkit-backend/mac/06-shown.png) | Hold-to-peek: gone, then back |
| [07](../verification/phase4/appkit-backend/mac/07-over-fullscreen.png) | The bar over the game's own full-screen Space |
| [01b](../verification/phase4/appkit-backend/mac/01b-sck-control.png), [08](../verification/phase4/appkit-backend/mac/08-excluded-capture.png), [09](../verification/phase4/appkit-backend/mac/09-sck-capture.png) | Capture, below |

**The sheet and the keyboard.** The click made the sheet key. AppKit then reported our app as active, but the workspace's frontmost app stayed the game. By the time the sheet had closed, our app was no longer active (`was_active=false`), so there was nothing to hand over; the game was frontmost and got the next key. The `yieldActivationToApplication:` path has therefore never run.

**Capture.** With `sharingType = .none`, a ScreenCaptureKit screenshot of the whole display (`SCScreenshotManager`, no window left out) showed the game where the bar was: `[81,118,175]`, the game being `[82,120,175]`. The control, the same tool on an overlay with sharing on, showed the bar (`[16,22,33]`). So on macOS 26.6 the setting holds for this kind of ScreenCaptureKit capture, against the research note ("screen_capture.md" section 2). `SCStream` video and the system's own recorder were not measured, and Apple promises nothing here, so the backend still reports `NotExcluded`.

**A bug this run found: washed-out colours.** The backend took an sRGB surface format, as the Win32 one does. iced's `web-colors` feature (on by default) makes its pipelines write colours that are already sRGB-encoded, so the GPU encoded them a second time: the sheet's background came out as `[70,73,84]` instead of `[15,17,22]` ([before](../verification/phase4/appkit-backend/mac/before-04-settings-srgb-surface.png), [after](../verification/phase4/appkit-backend/mac/04-settings.png)). `gpu.rs` now picks the format by `iced_graphics::color::GAMMA_CORRECTION`, as iced_wgpu's compositor does, and the e2e checks the colour. **The Win32 backend on `main` still has it**: its [committed sheet](../verification/phase3/win32-backend/08b-settings-sheet.png) has the background `[69,73,85]` and cards `[86,91,106]`, where Linux draws `[15,17,23]` and `[24,27,37]`. That fix is not in this branch.

## Not checked

- Moving between screens with different backing scales: the Mac has one screen.
- The cooperative hand-over of the activation: never needed in the runs (above).
- `HideWindow` and `ShowWindow`: the app does not use them.
- ScreenCaptureKit video streams, and macOS versions other than 26.6.
- Whether `NSCursor` changes from a never-active app show.
- Minor: on exit calloop logs "Failed to write a ping: Broken pipe" a few times, because the runtime's wakers outlive the channel. Nothing is lost.
