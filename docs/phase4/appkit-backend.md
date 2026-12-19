# Phase 4: the AppKit overlay backend

`iwannaread overlay` on macOS runs on an AppKit backend inside the vendored iced_layershell, the way the Win32 backend does on Windows (ADR 0001 and 0002, [surface API](../surface-api.md) "Phase 4: what the AppKit backend must implement"). There is no winit anywhere in it. `iwannaread run` still refuses on macOS: wiring the pipeline is separate work.

**State:** built and checked on Linux (cross-checks for `aarch64-apple-darwin`, the Linux and Windows gates, the nested overlay e2e). The run on the Mac (`scripts/mac/overlay-e2e.sh`) has not happened yet, so every behaviour below is a design backed by the S6 AppKit prototype ([S6 AppKit](../spikes/S6-appkit.md)), not yet a result. No ROADMAP item is ticked by this report.

## What is built

- `third_party/iced_layershell/src/appkit/` (patch `patches/exwlshelleventloop/0007-appkit-backend.patch`; `third_party/layershellev/README.iwannaread.md` "The seventh patch"):
  - `sys.rs`: the two classes. `IwrLayershellPanel` is an `NSPanel` (borderless, `.nonactivatingPanel` from creation, clear, no shadow, never hidden on deactivate) that is key-capable only for a sheet. `IwrLayershellView` is a flipped view that forwards the mouse, the scroll wheel, keys, modifier changes and backing-scale changes to a thread-local queue. It also holds the screens (named by display UUID, frames flipped against `NSScreen.screens[0]` into global top-left points, integer backing scale) and the wake-up event that other threads post.
  - `gpu.rs`: iced_wgpu on Metal through the view's `CAMetalLayer` (`opaque = false`, `contentsScale` set to the backing scale, an sRGB colour space), with `CompositeAlphaMode::PostMultiplied`. It refuses to start without it rather than fall back to tiny-skia (a black overlay).
  - `mod.rs`: the daemon loop, mirroring `win32/mod.rs`. It pumps `nextEventMatchingMask:untilDate:` with the next redraw as its deadline, and the runtime's actions arrive on a calloop channel. Surfaces are placed with the shared `x11/geometry.rs`.
- Levels: overlay 1000 (`.screenSaver`), input proxies 1001, sheets 1002. Collection behaviour `canJoinAllSpaces | canJoinAllApplications | fullScreenAuxiliary | stationary | ignoresCycle`; `orderFrontRegardless`.
- Click-through: the overlay panel has `ignoresMouseEvents = true`. The input region is one non-activating proxy panel per rectangle (no proxy when the region is empty, one over the whole surface for "everything"). It is never toggled from a timer (S6: that misrouted the first click).
- Keyboard: `None` gives `canBecomeKey = false`. `OnDemand` (the Settings sheet) makes the panel key-capable: it becomes key only when it is clicked. S6 measured that the click also activates our app ([S6 AppKit](../spikes/S6-appkit.md)), so the backend follows the Win32 rule. An `NSWorkspace` observer remembers the last few other apps that were active (never ours). When the sheet closes or hides while ours is active, the backend activates the newest one that still runs and is not hidden, and logs `appkit key status handed back` with `to_pid`, `accepted` and the frontmost pid. It uses `yieldActivationToApplication:` and then `activateFromApplication:options:`, naming our app as the source. This is the hand-over that cooperative activation (macOS 14 and later) honours. There, `activateWithOptions:` with `ActivateIgnoringOtherApps` is deprecated and its flag ignored, and it stays only as the fallback before macOS 14. `iwr_surface::AppKit::check` refuses `Exclusive`, and refuses `OnDemand` on an overlay surface (not a sheet), with the same error as Win32.
- Capture: every panel keeps `sharingType = .none` (`IWR_APPKIT_SHOW_IN_CAPTURE=1` keeps `.readOnly` for evidence runs). That keeps the panels out of legacy CGWindowList captures, but Apple documents that it affects only those, and from macOS 15 ScreenCaptureKit captures by other apps can record the overlay (research notes, `screen_capture.md` section 2). So `iwr_surface::AppKit` reports `NotExcluded`, in its capabilities and in `capture_exclusion`. iwannaread's own capture leaves our windows out with its ScreenCaptureKit content filter, which is the capture source's `excludes_overlays`, not the surface backend's.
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

### Linux: the nested overlay e2e

`scripts/e2e/overlay.sh sway 170 <out>` on this branch (built with `cargo build --workspace`; load average 97.07 126.20 117.24 at the start, on a shared machine): 56 passed, 0 failed, the same count as `main` in [the Win32 report's run](../phase3/win32-backend.md#linux-the-nested-overlay-e2e-on-this-branch-and-on-main). `main` was not built again for this run: its streamed-line screenshot from that report is pixel-identical to this run's (`magick compare -metric AE -fuzz 2%`: 0). Evidence: [`nested/`](../verification/phase4/appkit-backend/nested/).

## The Mac e2e (to run)

`scripts/mac/overlay-e2e.sh` starts `scripts/mac/overlay-e2e-scenario.sh` inside the S6 runner app (`spikes/appkit-overlay/harness/Runner.swift`, started with `open`, so its two grants apply), with the S6 test app as the game. Every click is guarded: the runner refuses a click unless the topmost window under the point is the expected test window.

```sh
IWR_MAC_HOST=user@host scripts/mac/sync.sh run build --release -p iwannaread
IWR_MAC_HOST=user@host scripts/mac/overlay-e2e.sh <name>   # refuses on a locked session
```

It checks the following:

| Point | Checks |
|---|---|
| Opens over the game, takes nothing from it | backend `appkit`; one output per screen; the surface covers its screen; the game is still frontmost and kept its key window; level 1000, the collection behaviour, `ignoresMouseEvents`, never key (backend log); the window list shows the overlay at layer 1000 |
| Draws with per-pixel alpha | the game's exact colour beside the panel; a darker backplate |
| Click-through | a click on the panel body and on a transparent area reaches the game; keys reach the game; the overlay got no key; the window at the grip is the overlay's proxy panel |
| Input region and Arrange | the Reading region is one grip; a grip click enters Arrange without taking focus; the region then covers the surface; a drag moves the panel by (+180, −120) |
| The sheet | `ctl settings` opens it at level 1002 without taking focus; a click makes it key (who is frontmost then is recorded); typed keys do not reach the game; Escape closes it; afterwards the game's app is frontmost and ours is not active (and, when ours was active, the hand-back asked the game to activate and was accepted); keys reach the game again; the game lost the activation only between the click and the close |
| Hide and show | `ctl peek on` takes every overlay window off screen and the game shows at the panel; `peek off` brings it back |
| Full-screen game | the overlay stays on screen on the game's full-screen Space and draws over it |
| Capture | without the switch: `sharingType` 0 in the log and the window list; a legacy `screencapture` at the panel; a ScreenCaptureKit capture as another app would take it (`scripts/mac/sck-shot.swift`: a display filter that leaves no window out), recorded as `screencapturekit_sees_the_overlay`; `iwannaread probe` reports `not-excluded`; the window at the grip is still ours |
| Redaction | the scenario replaces display UUIDs with `display-1`, … and the home folder with `~` in every text file before it ends, and keeps only OS, model and resolution lines in `env.txt`; `overlay-e2e.sh` greys out the rounded corners of the game's window and of the sheet (the desktop shows there) and the strip above a full-screen game |
| Scale change | needs a second screen with another backing scale; the run records whether one is attached |

## Not checked yet

- Everything in the table above: the Mac's session was locked for this whole lane.
- Moving between screens with different backing scales: the Mac has one built-in screen.
- Whether `NSCursor` changes from a never-active app show.
- Whether the cooperative hand-back is accepted on macOS 26 (the `accepted` field and the frontmost checks answer it).
