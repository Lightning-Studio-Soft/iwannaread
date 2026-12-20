# X11 global hotkeys

ROADMAP Phase 2, "Hotkeys via `global-hotkey`": a `HotkeyProvider` for X11 sessions, so the global shortcuts work there as the portal's GlobalShortcuts do on Wayland. Facts for later work: agent-notes/capture.md "X11 global hotkeys".

## What was built

- `crates/bus/src/x11.rs`: `X11Hotkeys` (Linux only), id `x11-xgrabkey`. `XGrabKey` on the root window through `x11rb` over libxcb (loaded at run time, as `iwr-capture` does).
- It binds the same actions with the same defaults and settings as the portal provider: the same `Hotkey` list (`toggle-arrange` Alt+Shift+T by default, `snapshot`, from the saved settings), parsed by the same `Trigger::parse`. `register` returns each id with its trigger in the portable syntax (`Alt+Shift+T`; empty for an action with no trigger). New: `Trigger::describe`, `Rung::X11`.
- A key another client holds does not fail `register`: the free keys are grabbed, and the held action comes back with an empty trigger, which the app already shows as keyless (`HotkeysKeyless`, with a warning in the log). `X11Hotkeys::held()` gives the reason, e.g. `F7 (for snapshot) is held by another program`. A trigger asked for twice in one call is `HotkeyError::Conflict`, a bad trigger is `InvalidTrigger` (both before anything changes: earlier grabs stay), no display is `Unavailable`, and a dead X connection fails the whole provider with nothing grabbed. Any other refusal of one key (no such key on the keyboard, an X error on the grab) leaves only that key unbound, with a sentence in `held()`, as `BadAccess` does. Nothing panics.
- Dropping the provider ungrabs, wakes the reader with a client message to a window of its own, and joins it.
- `wait` blocks on a channel fed by a thread that blocks in `wait_for_event`. No timer anywhere.
- App: `with_x11_fallback` in `crates/app/src/shell.rs` swaps the provider in when `detect_provider` fell to CLI verbs, `iwr_surface::detect` says X11 and `WAYLAND_DISPLAY` is unset. Otherwise nothing changes.

## Decisions to know about

1. **`x11rb` instead of the `global-hotkey` crate.** Its X11 backend is the same `XGrabKey`, but its thread sleeps 50 ms between looks (about 20 wake-ups a second, against the brief's "never a polling loop"), `register` returns `Ok` when the thread never got a display, and events come through one process-wide channel. The grab code is about 60 lines, so it is done here. `global-hotkey` 0.10.0 (MIT OR Apache-2.0) is not a dependency; Windows and macOS will use it in phases 3 and 4. `x11rb` 0.14 is MIT OR Apache-2.0 and already in the tree through `iwr-capture`; `cargo deny check` passes.
2. **Real X11 sessions only.** Under XWayland (GNOME, Weston) the backend is X11 too, but a root grab sees keys only while an XWayland window has focus, and the provider would claim to work. Those sessions keep the CLI verbs.
3. **Gated to Linux.** `x11.rs` and its dependency are `cfg(target_os = "linux")`; the cross-platform parts that changed are `Rung::X11` and `Trigger::describe`. The example has a `main` that exits with a message off Linux. Windows and macOS builds are checked in `cross-checks.txt`.
4. **A conflict is per key.** A held key is keyless and the rest work (the first version failed the whole call; the verifier asked for this).

## Evidence (docs/verification/phase2/x11-hotkeys/)

| File | What it shows |
|---|---|
| `cargo-test-iwr-bus.txt` | the full, unedited output of one `cargo test -p iwr-bus -- --nocapture` (unit tests, `tests/x11_hotkeys.rs` among the integration tests) |
| `loop-x11-hotkeys-test.txt` | `tests/x11_hotkeys.rs` three times with `IWR_X11_TEST_DISPLAY=:286` and three with `:287` |
| `xdotool-run.txt` | `scripts/e2e/x11-hotkeys.sh` on Xvfb :286 with xdotool: Alt+Shift+T and F7 fire once each; Ctrl+F7 and Alt+T fire nothing; a second client asking for F7 (held) and F9 (free) gets F9 and a keyless F7 with the reason; F7 is free after the holder exits |
| `cross-checks.txt` | `cargo test --no-run --target x86_64-pc-windows-gnu` (in `.#windows`), and `cargo check --all-targets` for `x86_64-pc-windows-msvc` and `aarch64-apple-darwin`, all `-p iwr-bus`: exit 0 |
| `gates.txt` | fmt, `clippy --workspace --all-targets -D warnings`, `cargo deny check` and the app's `shell` tests |

Commands, from the worktree root (`CARGO_BUILD_JOBS=8 CARGO_INCREMENTAL=0`):

```sh
nix develop -c cargo test -p iwr-bus
IWR_X11_TEST_DISPLAY=:287 nix develop -c cargo test -p iwr-bus --test x11_hotkeys
nix develop -c scripts/e2e/x11-hotkeys.sh 286
nix develop .#windows -c cargo test --no-run --target x86_64-pc-windows-gnu -p iwr-bus
nix develop -c cargo check --target x86_64-pc-windows-msvc -p iwr-bus --all-targets   # and aarch64-apple-darwin
```

The tests refuse any display whose number parses to 0 (`:0`, `:0.0`, `unix:0`); the "no server" display is a number from 900 up with no lock file or socket, not one of the reserved 286-287.

What `tests/x11_hotkeys.rs` asserts, on a fresh Xvfb (`:286`, never `:0`): `connect` to a display with no server is `Unavailable`; `register` returns the triggers; nothing fires before a key; Alt+Shift+T and F7 each fire once; they still fire with Caps Lock on; Alt+T, Alt+Shift+Ctrl+T, Super+F7 and T alone fire nothing; a second client asking for `Ctrl+F8`, the held `F7` and `Ctrl+F9` gets F8 and F9 granted, F7 keyless with the reason in `held()`, and F8 and F9 fire while F7 still goes to the holder; asking for only the held key is no error and grants nothing; a duplicate trigger and a bad trigger are refused; re-registering lets go of the old keys; dropping the holder (under 2 s) frees F7 for the second client; Super+F7 fires. `waiting_does_not_poll` reads `voluntary_ctxt_switches` of the reader thread from `/proc` over a 2 s idle `wait`: 0 (a 50 ms poll would be about 40). The loop log has the repeat runs.

## Not checked

- The app on a real X11 session with the provider picked: done in `scripts/e2e/x11-run.sh` (docs/phase2/x11-overlay.md): the app picked `x11-xgrabkey`, and Alt+Shift+A typed with xdotool entered and left Arrange without reaching the game.
- A held key's auto-repeat (XKB `DetectableAutoRepeat` is requested, and a key is ignored until its release); XTEST sends no repeats, so no test covers it.
- Keyboards where Alt or Super are not Mod1 or Mod4. Windows and macOS were compiled (`cross-checks.txt`), not run.

## Next

- Settings' keyless text says the desktop bound the shortcut to no key; for a held X11 key a sharper message (another program holds it) would help, and the app does not yet read `X11Hotkeys::held()`.
- Run the app on an X11 session (a nested Xvfb with a window manager) once the X11 overlay backend exists, and tick ROADMAP.
