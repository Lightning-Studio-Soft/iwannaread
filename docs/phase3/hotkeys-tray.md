# Global hotkeys and the tray icon on Windows

Phase 3 work item: iwannaread's global hotkeys and tray item on Windows, matching what Linux has (the
GlobalShortcuts portal and `XGrabKey` providers; the StatusNotifierItem tray). The code is in `crates/bus`:
`src/winhotkey.rs`, `src/tray/windows.rs`, `Trigger::to_windows` in `src/hotkey.rs`. The wiring in `crates/app` is
not done here; it was done later, in [app-windows.md](app-windows.md) (the tray, the hotkeys and read on press run inside `iwannaread run`, 92 of 92 checks). What the app calls: [What `crates/app` must call](#what-cratesapp-must-call).

## What was built

**Hotkeys: `iwr_bus::winhotkey::WindowsHotkeys`** (a `HotkeyProvider`; id `windows-registerhotkey`).

- One thread with a message queue and no window. `RegisterHotKey` with a null window posts `WM_HOTKEY` to the
  registering thread, so registering, unregistering and receiving all happen there. `register` posts a thread message
  and waits (5 s at most) for the answer; `wait` blocks on a channel the thread feeds, as the X11 provider does.
- Every key carries `MOD_NOREPEAT`: holding it fires once. `register` replaces what an earlier call bound, dropping the
  provider unregisters everything and joins the thread.
- **A held key** (`hold-` ids, `hotkey::HOLD_PREFIX`): `RegisterHotKey` only says a key went down. After a `hold-` id
  fires, the thread polls `GetAsyncKeyState` every 10 ms and reports `hold-peek:released` (`hotkey::released`) when the
  key is up, like the portal's `Deactivated` and X11's key release.
- **A combination another program holds** (`ERROR_HOTKEY_ALREADY_REGISTERED`, or `ERROR_ACCESS_DENIED` for keys Windows
  keeps): handled as the X11 provider does. The call succeeds with the other keys bound, that key comes back with an
  empty trigger (the app shows it as keyless), and `HotkeyProvider::unavailable()` (also `WindowsHotkeys::held()`) gives an
  `(action id, sentence)` pair each, for example
  `Ctrl+Shift+F13 (for other) is held by another program`. A trigger asked for twice in one call is
  `HotkeyError::Conflict`; an invalid trigger is `InvalidTrigger`.
- **Any other `RegisterHotKey` error on one combination** (`ERROR_INVALID_PARAMETER`, 87, say) is per key too, the same on
  every platform: that key is keyless and the others stay bound, with a sentence naming the combination, the action and
  the error, for example `Ctrl+F24 (for snapshot) was refused by Windows: error 87`. X11 does the same for a key the
  keyboard does not have and for a grab the server answers with an error other than `BadAccess`. Only a failure of the
  whole mechanism is an error for the provider: no desktop here, a broken X connection there.
- **No desktop** (a service or an SSH shell: `ERROR_REQUIRES_INTERACTIVE_WINDOWSTATION`, 1459):
  `HotkeyError::Unavailable`.
- `hotkey::default_provider()` and `detect_provider()` return it on Windows (`Rung::Windows`) instead of `StubHotkeys`;
  when it cannot start they return `CliVerbHotkeys` (`Rung::CliVerbs`, reason says so), so the `iwannaread ctl <verb>`
  message stays. macOS gets the Carbon provider (docs/phase4/platform.md).
- `Trigger::to_windows()` maps the portable syntax to `MOD_ALT 1 | MOD_CONTROL 2 | MOD_SHIFT 4 | MOD_WIN 8` and a
  virtual key: letters and digits are their ASCII codes (the key that types the letter on the active layout), `F1` to
  `F24` are 0x70 to 0x87, and the named keys their `VK_*`. It is pure and tested on every OS.

**Choice: `windows-sys` directly, not `global-hotkey`.** `windows-sys` is already a dependency of `iwr-bus` (0.61), so
this adds nothing to `cargo deny`. `global-hotkey` delivers through one process-wide channel (the app, its tests and
the tools each want their own provider), needs the event loop of the thread that made its manager (the app's is iced's),
and has no way to report that a held key was let go, which `hold-peek` needs. The direct code is about 250 lines.

**Tray: `iwr_bus::tray::{TrayIcon, TrayPause, TrayAction, TrayOptions}`** now exist on Windows with the Linux API.
`tray.rs` keeps the shared types and the icon drawing (`icon_argb`, one picture for both); `tray/linux.rs` is the old
ksni code, moved (`git mv`) without behaviour changes; `tray/windows.rs` is new.

- A thread makes a hidden top-level window (message-only windows do not get the `TaskbarCreated` broadcast, which says
  Explorer restarted and the icon must be added again) and runs its message loop. `Shell_NotifyIconW(NIM_ADD)` adds the
  icon with the `NOTIFYICON_VERSION_4` callbacks; `NIM_DELETE` runs when the window is destroyed.
- Left click or Enter on the icon is `NIN_SELECT` / `NIN_KEYSELECT` and gives `TrayAction::Activate`;
  `WM_CONTEXTMENU` opens a popup menu (`TrackPopupMenu`) with Arrange, Settings, Pause (checked when paused), a
  separator and Quit, the Linux items in the Linux order. Pause toggles the checkmark, turns the icon grey and the
  tooltip to "Paused", and fires `TrayAction::Pause { paused }`.
- `TrayIcon::set_paused` and `TrayPause::set_paused` post a message to the window, so any thread may call them, and do
  nothing once the icon is dropped. Dropping the `TrayIcon` closes the window (the icon is removed) and joins the thread.
- `spawn` returns `TrayError::Start` with a sentence when the shell does not take the icon (no Explorer), as Linux
  does without a tray host.
- I used no `tray-icon` crate: it would bring `muda` and its own loop in for one window class, one `Shell_NotifyIconW`
  call and one `TrackPopupMenu`.
- The icon is the same procedural drawing the Linux tray sends (a rounded blue tile with three white text lines, grey
  when paused), at the system's small-icon size (`SM_CXSMICON`). `packaging/icons/` holds only the SVG, which the Linux
  tray does not use either.

## What `crates/app` must call

Nothing new in the signatures: it is the code `crates/app/src/shell.rs` already has, with `cfg(target_os = "linux")`
lifted for these two calls.

1. **Tray:** `TrayIcon::spawn(TrayOptions::default(), |action| ...)` and keep the `TrayIcon` (dropping it removes the
   icon); `TrayIcon::pause_handle()` for the overlay's pause state; map `TrayAction` as on Linux. `iwr_bus::tray` is
   now compiled on Linux and Windows (`cfg(any(target_os = "linux", windows))`).
2. **Hotkeys:** `detect_provider(&PortalOptions::new(APP_ID))` now returns the Windows provider on Windows (the options
   are ignored). Then the same `register(&keys)` and `wait(500 ms)` loop as for the other providers.
   `with_x11_fallback` is a no-op there. Differences the app should handle:
   - **Keyless ids.** `run_hotkeys` already collects the ids whose `how` is empty into `HotkeysKeyless`. Right after
     `register`, call `detected.provider.unavailable()` (a new default method on `HotkeyProvider`, empty unless a
     provider has something to say; implemented by the Windows and X11 providers) to get `(id, sentence)` for each key
     another program holds, and log or show the sentence instead of the generic "the desktop bound this shortcut to no
     key" (wrong on Windows and X11). On Windows also offer `iwannaread ctl <verb>` for those ids.
   - `register` can return `HotkeyError::Unavailable` (no desktop); the app logs "hotkeys unavailable" and returns,
     which leaves the CLI verbs as the only route. A Windows launcher can bind `iwannaread ctl toggle` the same way.
   - The `hold-peek` and `hold-peek:released` ids work as on Linux.
3. Default triggers: Windows keeps `Alt+Shift+T`-style combinations free for apps; games bind plain keys, and
   `RegisterHotKey` takes the key away from the focused program, so the defaults in Settings are what decide whether a
   game loses a key. Nothing to change in `bus`.

## Tests

| What | Where | Result |
|---|---|---|
| Key parsing and the mapping to `MOD_*` and `VK_*` (`triggers_map_to_windows_modifiers_and_virtual_keys`, plus the existing parser tests), the entries and the twice-asked check, the menu items, the icon pixels and the `HICON` at 16 to 48 px | `cargo test -p iwr-bus --lib` on Linux | 46 passed (all `crates/bus` tests pass) |
| The same, as Windows binaries, with the Windows-only tests (the `Registrar` fake tests for timeouts, the late-answer race, taken keys and drops; the real `RegisterHotKey` taken-combination test) | `nix develop .#windows -c cargo test --target x86_64-pc-windows-gnu -p iwr-bus --lib` (Wine) | 52 passed of 53 lib tests; the one failure is `control::tests::round_trip_over_a_real_socket`, which Wine cannot run (a second named-pipe server claims the name) and CI skips |
| The same, natively | `scripts/windows/sync.sh test -p iwr-bus` on the PC (4 test threads) | 53 passed of 53 lib tests (and the integration tests). Over SSH there is no desktop: the real-registration test skips itself on error 1459 and the tray test takes the "no Explorer" branch |
| The desktop run below | `scripts/windows/hotkeys-tray.sh` | 17 checks passed, 0 failed |

## The run on the Windows PC

Windows 11 Home build 26300, the logged-in session, through the guarded harness. The commands:

```sh
flock -w 10800 ~/.cache/lanes/locks/winpc.lock bash -c \
  '<clean-remote.sh win> && IWR_WIN_HOST=user@host nix develop --builders "" -c scripts/windows/hotkeys-tray.sh'
```

`scripts/windows/hotkeys-tray.sh` builds the example `crates/bus/examples/win_hotkeys_probe.rs` natively, builds the
S6 spike (the test game `iwr-w32-game` and `iwr-w32-probe`), and runs `scripts/windows/hotkeys-tray.ps1` on the desktop
through `windows-session.ps1`. It refuses to start when the desktop was used in the last minute (no `-Force` exists in
it). The test game is a small window; the keys are injected by `iwr-w32-probe input` with a new step,
`key CHORD [HOLD_MS]` (virtual-key events, for example `key ctrl+shift+f13 500`; `type` sends Unicode events, which
hotkeys do not see), refused unless one of the test's own windows is in the foreground. The probe example registers
`toggle-arrange` on Ctrl+Shift+F13, `hold-peek` on Ctrl+Shift+F15 and `snapshot` on Ctrl+Alt+Shift+F16, asks for the first
again from a second provider, adds the tray icon, posts the tray's own click and menu messages to its window (the
shell's clicks are not ours to inject), and logs every event as a JSON line. After the run nothing was left: no
process, no scheduled task, no registered hotkey.

Evidence in `docs/verification/phase3/hotkeys-tray/`: `checks.txt` (every check, plus INFO lines), `hotkeys.jsonl` (the
provider and tray events), `game-GAME.jsonl` (what the game received), `driver.log`.

What it proves:

- **Fires with the game focused.** The game is the foreground window (checked with `fg` before and after). Injected
  Ctrl+Shift+F13 gives `activated toggle-arrange`; Ctrl+Alt+Shift+F16 gives `activated snapshot`.
- **The game does not get the bound combination.** The control press, with nothing registered, shows the game receiving
  F13 (`WM_KEYDOWN` vk 124). With the provider up, the same press leaves the game with only Ctrl and Shift
  (`INFO keys the game did get ...: 17,16`), no F13, and no F16 for the Alt chord. After the probe exits, F13 reaches
  the game again.
- **An unbound key is left alone.** F14 reaches the game and fires nothing.
- **Held key.** Ctrl+Shift+F15 held for 500 ms gives `hold-peek`, then `hold-peek:released` 522 ms later.
- **A taken combination.** A second provider asking for Ctrl+Shift+F13 gets it back keyless and
  `held()` says `Ctrl+Shift+F13 (for other) is held by another program`.
- **Unregister on drop.** After the provider is dropped, a new one binds all three combinations with nothing held.
- **Tray, added and removed.** `Shell_NotifyIconGetRect` for the icon's window and id returns S_OK and the rectangle
  (3467,2076,3523,2160) while the icon is up, and fails (`0x80004005`) once the `TrayIcon` is dropped. The same click,
  menu and pause messages the shell sends gave `Activate`, `Arrange`, `Settings`, `Pause { paused: true }`,
  `Pause { paused: false }` and `Quit` to the callback.

The screenshot, `01-notification-area-icon-rect.png`, is a capture of that rectangle and nothing else, **and it does
not show the icon**: Windows 11 puts a new notification-area icon into the overflow flyout, so the rectangle the shell
gives is the overflow button's (the chevron). The same capture after the drop is pixel-identical, so it proves only
where the shell put the icon. The icon's own pixels were not captured (opening the flyout means clicking the person's
taskbar, which the harness does not allow); the drawing is covered by the pixel test and the `HICON` test. The
`TB_BUTTONCOUNT` probes of the classic toolbar return nothing on this Windows build, because Windows 11's taskbar has no
such toolbar; they are logged as `null`, not used as evidence.

## Not checked

- A real click on the tray icon and on the popup menu (the shell's clicks are not injected on the person's desktop). The
  window procedure's code for `NIN_SELECT` and `WM_COMMAND` ran from posted messages; `WM_CONTEXTMENU` and
  `TrackPopupMenu` itself did not run. Needs the maintainer's say-so, or a person pressing it once.
- Explorer restarting (`TaskbarCreated` re-adds the icon): coded, not run.
- A game that reads `WM_SYSKEYDOWN`: an Alt chord reaches a game as `WM_SYSKEYDOWN`, which the test game does not log.
  The Alt chord (F16) was proven to fire and not to come through as a plain `WM_KEYDOWN`; the unit test covers `MOD_ALT`.
- Other keyboard layouts: letters and digits use the ASCII virtual keys, as `RegisterHotKey` users do.
- macOS: not part of this report. Its hotkeys (Carbon `RegisterEventHotKey`) and menu-bar item are built and ran on a Mac: [docs/phase4/platform.md](../phase4/platform.md).

## Nothing outlives a failure (review fixes)

- `TrayIcon::spawn` that times out sets a cancelled flag the tray thread checks before it makes its window, before it
  adds the icon and after, and closes the window itself if it is already up, so a late thread never leaves an icon or
  calls `on_action`. Both icons are destroyed when only one could be made (`make_pair`).
- `WindowsHotkeys::new` that times out flags the thread, which returns when its queue exists (or gets a quit message if
  it answered a moment earlier). `register` that times out cancels the request through a three-state flag that the
  thread and the caller settle once (`PENDING`, `DONE`, `CANCELLED`): a request answered late is undone, one never taken
  is withdrawn, and a clear message drops what an earlier call bound, so after an error nothing is bound.
- Both `Drop`s wait at most two seconds for the thread (`join_bounded`) and leave a stuck one to finish by itself.
- Tests without a desktop: the Win32 calls sit behind a small `Registrar` trait with a fake that can be slow or hold a
  key, so the timeout, late-answer, taken-key and drop tests run over SSH and under Wine. The desktop run above was
  repeated after the change: 17 of 17, with the same events.
- **Sequence numbers.** Every `register` has a number, carried in its `MSG_REGISTER` as `wParam`; the thread takes
  from the slot only the request with that number, so the stale message of a request that timed out untaken cannot
  take (and have undone by its old `MSG_CLEAR`) the request made right after. Test:
  `a_retry_after_an_untaken_timeout_stays_bound` (a slow request, one that times out untaken, then a fast one): it
  failed before the change (`register` said bound, nothing was) and passes after. A `register` whose request the
  thread had already settled as `DONE` waits for the reply however long it takes, instead of giving up after a second
  and returning an error with keys bound.
