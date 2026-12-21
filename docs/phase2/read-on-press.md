# Read on press (Enter, Space or a click)

ROADMAP Phase 2 "Enter/click-triggered capture". It is LunaTranslator's mode: a visual novel's line is read right after the player presses Enter or Space or clicks, and the game's own animations in between are not read. It works on **X11 only. Wayland has read-now instead**, and so does every other source.

Code:
- `crates/bus/src/press.rs`: the `PressWatch` trait, the X11 watcher, and the reasons where watching can't be done;
- `crates/pipeline/src/capture.rs`: `reads_now`, `PRESS_WINDOW`, `Loop::arm`, `start_press_watch`;
- `advanced.read_on` in `crates/store/src/settings.rs`;
- the Settings field "Read the text" in `crates/app/src/settings.rs`.

## What it does

`advanced.read_on` (`--read-on`, `ctl setting read-on ID`) is one of:
- **`changes`** (default): the change gate reads every change once it settles, as before;
- **`presses`**: a settled change is read only within 3 s (`PRESS_WINDOW`) of Enter, Space, keypad Enter or a left click in the game's window. Other changes are seen and dropped (`settled_unread` in the log, `unarmed_settles` in the summary);
- **`shortcut`**: read only on the read-now shortcut.

Both modes also read once when reading starts, so the line already on screen shows.

**The read-now shortcut** works in every mode: the `retranslate` hotkey (Alt+Shift+R by default, through the existing providers: the GlobalShortcuts portal, XGrabKey on X11, or `iwannaread ctl read-now` bound in the compositor), and `Command::ReadNow`. It reads the current picture even if nothing changed, and it doesn't take Enter from the game. Settings → Shortcuts lists it as "Read the text now".

**Where each source stands** (`iwr_bus::press::Unavailable::why`; Settings shows it under "Read the text", where the Enter / click option is then hidden):

| Source | Presses | Why |
|---|---|---|
| X11 session, a game window | watched | XInput 2.1+ raw events on the root window. No root, no grab, no input group, and the game still gets every key. |
| Wayland (any compositor, XWayland games too) | no; read-now | No protocol lets one app see another's input. The GlobalShortcuts portal could bind Enter, but it would take Enter from the game, and `/dev/input` needs the root-equivalent `input` group. Raw X events under XWayland arrive only while an X window has focus. |
| Portal stream, a screen | no; read-now | The captured thing is not an X11 window, so its focus can't be tested. |
| Capture card | no; read-now | The controller's presses never reach the PC: there are frames only. The change gate decides. |
| Windows | built (`windows-rawinput`, `crates/bus/src/winpress.rs`) | Raw Input with `RIDEV_INPUTSINK` on a message-only window, for any window capture (the handle is the game's `HWND`). It gets a copy of each key and click after the game does, so nothing is delayed or swallowed, with **no admin rights**; low-level hooks were not used because they sit in the input path and some anti-cheat software flags them. Keys count while `GetForegroundWindow` is the game, clicks when `WindowFromPoint` is in it; a held key counts once. PC run: docs/phase3/app-windows.md. |
| macOS | built, not wired (`quartz-event-tap`, `crates/bus/src/macpress.rs`) | A listen-only Quartz event tap: clicks need no permission, keys need Input Monitoring in System Settings. Ran on a Mac as a library, 28 of 28 desktop checks ([`docs/phase4/platform.md`](../phase4/platform.md)); the app does not call it until `iwannaread run` is on `main`. |

If `presses` is saved and the session can't watch them, the pipeline reads on changes and logs `{"event":"press_watch","watching":false,"why":…}`.

**How a press counts on X11** (`X11PressWatch`):
- It selects `XI_RawKeyPress` and `XI_RawButtonPress` for all master devices on the root.
- A key counts only if its keycode is one whose keymap holds Return, KP_Enter or space, and the top-level window with the input focus is the game's (its frame under a reparenting window manager).
- A click counts only for button 1, with the root child under the pointer being the game's.
- Everything else is dropped where it arrives.

**Privacy:** nothing says which key it was. A press is `Press::Key` or `Press::Click`, and the log line is `{"event":"trigger","from":"key"|"click"|"read-now"}`. No keycode, keysym or text is logged, stored or sent; the e2e check `no_key_contents_logged` greps for them.

**The Visual novel and Learning presets suggest it** (`Preset::suggests_read_on_presses`). On a session that can watch presses, while reading on changes, Settings says: Tip for visual novels: "Enter / click" reads each line right after you go on, and never the game's own animations. The preset doesn't set it, because not every session can watch presses: X11 and Windows can (macOS can too, once the app runs there), Wayland sessions and capture cards cannot (Settings then says why and offers the read-now shortcut), so the choice stays with the person.

## Evidence (`docs/verification/phase2/read-on-press/`)

`scripts/e2e/read-on-press.sh x11 301 OUT` and `read-on-press.sh sway 302 OUT`. Build first: `cargo build --release -p iwannaread -p iwr-minigames --bins; cargo build -p iwr-wl-input`. Load averages are in `*/loadavg-*.txt` (39–46 on the shared machine).

**X11** (Xvfb + openbox + picom, iwr-novel, a second window, xdotool: XTEST makes real raw events), **15/15** (`x11/results.json`; per-phase counts in `x11/phases.jsonl`, every trigger in `x11/triggers.json`):

| Phase | What happened | Lines shown → translations |
|---|---|---|
| start | the line on screen is read once | 1 → 1 |
| presses | Return, Space, a click on the scene, keypad Enter in the game: each line read right after its press | 5 → 5 |
| auto | `a` (the game's auto mode, not a trigger key): the game went on by itself for 14 s | 9 → 5 (changes seen, `settled_unread`) |
| other window | Enter, Space and a click in the other window (it logged the keys) | 9 → 5, no trigger |
| end | auto off, Enter in the game, then `ctl read-now` | 10 → 6; read-now read again |

In the other-window phase the game was on a choice menu, which waits for input, so the game didn't change then. That phase shows that presses elsewhere make no trigger (`no_trigger_from_other_window`); the auto phase shows that the game's own changes aren't read.

- [`x11/02-after-presses.png`](../verification/phase2/read-on-press/x11/02-after-presses.png): after the four presses, the bar shows line 5's translation.
- [`x11/03-auto-not-read.png`](../verification/phase2/read-on-press/x11/03-auto-not-read.png): the game in auto mode ("オート中") has moved on to 「……どうする？」 and its choice menu, while the bar still shows "I took out a faded envelope from my pocket." from the last press.
- [`x11/04-after-read-now.png`](../verification/phase2/read-on-press/x11/04-after-read-now.png): after Enter and read-now in the game, the bar shows the new line.
- [`x11/01-start.png`](../verification/phase2/read-on-press/x11/01-start.png): the first line, read at the start.

**Wayland** (nested sway), **6/6** (`wayland/results.json`):
- `--read-on presses` logs `press_watch` `watching: false` with the Wayland reason, and reads on changes.
- With `--read-on shortcut`, Enter advanced the game and nothing was read. `ctl read-now` (what a sway binding of the shortcut runs) then read and translated the new line:
  - [`wayland/02-shortcut-before.png`](../verification/phase2/read-on-press/wayland/02-shortcut-before.png): the game on 灯's line, the bar still on line 1;
  - [`wayland/03-shortcut-after-read-now.png`](../verification/phase2/read-on-press/wayland/03-shortcut-after-read-now.png): 灯 "It's late, sir! It's getting dark."
- [`wayland/01-settings-wayland.png`](../verification/phase2/read-on-press/wayland/01-settings-wayland.png) is the sheet opened; the field is below the fold there. The field with the reason is the golden `crates/app/tests/golden/sheet-midnight-pc-wayland-tiny-skia.png` ("Wayland lets no app see another app's keys or clicks…", with only "On change" and "Shortcut" offered). The other sheet goldens (a console) show the capture-card reason.

**Unit tests:**
- `iwr-bus press` (4): handles, the reasons, and only Return, KP_Enter and space keycodes;
- `iwr-pipeline` `changes_are_always_read_presses_only_inside_the_window`;
- `iwr-store` `read_on_ids_round_trip_and_default_to_changes`;
- `iwannaread` `read_the_text_says_why_presses_cannot_be_watched`, the form round trip, and the `retranslate` hotkey mapping to `ctl read-now`.

## Not done

- The macOS watcher (table above).
- A live run on a real X11 desktop with a commercial visual novel; the runs above use the mini game in Xvfb.
- The setup doesn't offer the mode; Settings does.
