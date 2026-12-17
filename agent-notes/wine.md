# Windows and Wine
Read before working on Windows builds and tests, cross-compiling, Textractor (hooked games) or the Win32 overlay under Wine.

## Tests that fail only elsewhere

- Run new crates' tests as Windows binaries under Wine: `nix develop .#windows -c cargo test --target x86_64-pc-windows-gnu -p <crate>`. They catch what Linux hides; in Phase 1, a SQLite WAL race at open.
- The `.#windows` shell has the MinGW linker and Wine (`wine64`). It clears `DISPLAY`/`WAYLAND_DISPLAY` so Wine never opens dialogs on the live desktop, and keeps its prefix in `/tmp/iwr-wineprefix-<uid>` (set `IWR_WINEPREFIX` for another place), which the shell creates.
- Type-check other targets with `for t in x86_64-pc-windows-msvc aarch64-apple-darwin; do nix develop -c cargo check --target $t -p iwr-ui -p iwannaread; done`.
- Crates that compile C (bundled rusqlite, `ring`) can't be `cargo check`ed for MSVC or darwin from Linux; use the Windows PC, Wine and the Mac (agent-notes/machines.md).
- **Native MSVC builds and tests on the Windows PC:** `IWR_WIN_HOST=… scripts/windows/sync.sh build` (every workspace target), `… sync.sh test --workspace`. Since 2026-12-01 the whole workspace builds there with no errors and no warnings in our crates (the vendored `iced_winit` warns); Linux-only code stays behind `cfg(target_os = "linux")`, Wayland-only tools print "Linux only". 473 of 475 tests passed on the first native run; the two failures were real (a test unwrapping a parse that Windows refuses by design, and a process-relative debug clock, now `QueryPerformanceCounter`).
- **Under Wine the Windows tests need the Windows ONNX Runtime and skip one test.** The Nix shell links the Linux ONNX Runtime, so `iwr-vision`'s tests fail to link for `x86_64-pc-windows-gnu` unless `ORT_LIB_LOCATION` points at the Windows DLL (`scripts/ci/ort.sh win-x64`, which prints it) and `WINEPATH` names the same directory. `control::tests::round_trip_over_a_real_socket` fails there (Wine's named pipe lets a second server claim the name) and passes natively, so CI skips it (`-- --skip round_trip_over_a_real_socket`). With both, the eight portable crates pass under Wine (458 tests, 2026-12-17).
- **The control socket on Windows is a named pipe** (`\\.\pipe\iwannaread-<user>`, `iwr_bus::control::socket_path`): local clients only, a Tokio task per connection, the first instance claims the name so a second overlay is refused. Its tests are the Unix socket tests (`crates/bus/src/control.rs`), run natively there.
- rustls' default `ring` provider needs a C toolchain for the target, so use rustls on Linux only and the platform TLS elsewhere.

## Windows apps under Wine

Textractor; report in `docs/phase1/hooked-wine.md`. `nix develop -c spikes/hooked-wine/scripts/run.sh x86|x64|x64-builtin` runs real Textractor into `TextractorSource` on displays 221–223.
- **Sandbox.** Run them inside `spikes/hooked-wine/scripts/sandbox.sh`. It gives a private network, PID, `/dev` and `/tmp`, so the apps cannot reach the live `:0`, the LAN, host devices or the buses. Set up the environment with `env.sh`: a scratch `WINEPREFIX`, `HOME` and XDG dirs, and `winemenubuilder` off, because it writes to `~/.local`. `enter.sh PID 'cmds'` joins a running sandbox.
- **Redirect every `wine` command's output to a file.** wineserver inherits stdout and stderr, so `wine … | tail` never returns.
- **Finding the processes.** A Wine process's argv[0] is its Windows path (`C:\games\x\x.exe`), and a Rust exe's comm is `main`, so `pgrep -x` misses it. Match `/proc/*/cmdline` instead.
- **32-bit Windows programs** need nixpkgs `wineWow64Packages.stable`; the `.#windows` shell's `wine64` runs 64-bit PE only. The i686 Rust std and MinGW GCC come from `spikes/hooked-wine/toolchain.nix`.
- **Clocks.** Under Wine 11, `QueryPerformanceCounter` is `CLOCK_MONOTONIC` in 100 ns ticks, within 1 µs. `GetSystemTimePreciseAsFileTime` is `CLOCK_REALTIME`.
- **Large integers in jq.** jq turns integers above 2^53 into doubles: FILETIME, and ns since 1970. Compare them in Rust or with bash integers.
- **Textractor 5.2.0 x64's built-in GDI hooks read one character** (the low 16 bits of the string pointer), so x64 tests need a hook code.
- **textractor_websocket 0.2.0 dies when a client vanishes without a WebSocket close.** On x86 Textractor exits, and on x64 the extension's server is gone. Always let `iwr-bus` close politely: drop the stream on a live runtime.

## Win32 GUI behaviour under Wine

The S6 Win32 overlay; report in `docs/spikes/S6-win32.md`, harness in `spikes/win32-overlay/scripts/` (displays 230–235).
- **Per-pixel alpha needs a compositing manager** on the private X server (`xcompmgr`). Without one, Wine draws layered windows with 1-bit alpha.
- **Two monitors:** Wine 11 reads monitors from RandR 1.4 CRTCs. Xvfb has one output, and the Xinerama fallback puts every head at 0,0. Use the rootless Xorg with the dummy driver (`spikes/win32-overlay/scripts/xorg-dummy.conf`, then `xrandr --addmode DUMMY1 …`).
- **With no window manager:**
  - The X focus is PointerRoot, so keys go to the X window under the pointer. Wine drops them there when that window's thread has no focus. Point at the game, or `xdotool windowfocus` its X window.
  - X stacking follows only a window's first rise to the top of the Win32 z-order. Assert z-order with `EnumWindows` (`iwr-w32-probe windows`), not from screenshots.
- **Never `cp` over a running `.exe`:** Wine maps the file, and the process crashes ("failed to set FLS value"). Copy binaries into the prefix before starting them.
- **Gaps:**
  - `SetWindowDisplayAffinity` is a stub (`FALSE`, `ERROR_NOT_ENOUGH_MEMORY`).
  - `DefWindowProc` answers `MA_ACTIVATE` even for `WS_EX_NOACTIVATE` windows.
  - `HTTRANSPARENT` over another process's window drops the click.
