# Linux before and after: Settings and a hotkey another program holds

The Windows app work changed one sentence that Linux shows: on X11, when another program already holds one of the app's hotkeys, Settings' Shortcuts section now gives the hotkey provider's own sentence for that key (`HotkeyProvider::unavailable()`, `crates/app/src/settings.rs`, the `hotkeys_held` lines), instead of the general hint written for KDE.

Taken with [`take.sh`](take.sh) on 2026-12-18 in a nested X11 session (Xvfb + openbox + picom, 1280x800 at 96 dpi), never the live desktop: before from a worktree of `main` at 0177cf85 on display 160, after from this branch at fa90d298 on display 161 (2026-12-19, retaken after the sentence's backticks became quotes), same size, same steps. The `x11_hotkeys` example from `iwr-bus` grabs Alt+Shift+A (the default "Move or resize the overlay", `toggle-arrange`) first; then `iwannaread run --window iwr-game --capture x11 --translator opus-mt --tm off` starts with its hotkeys on, `ctl settings` opens the sheet, and 35 wheel steps scroll it to its end.

```sh
cargo build --release -p iwannaread -p iwr-minigames --bins && cargo build -p iwr-bus --example x11_hotkeys   # in each checkout
HELD_NOTCHES=35 nix develop -c docs/verification/phase3/app-windows/linux/take.sh <main checkout> 160 <out>
HELD_NOTCHES=35 nix develop -c docs/verification/phase3/app-windows/linux/take.sh <branch checkout> 161 <out>
```

| Shot | What it shows |
|---|---|
| [01-held-key-before-main.png](01-held-key-before-main.png) | `main`: under the shortcuts, "These shortcuts have no key: your desktop has not given them one yet, or another program already uses it. On KDE, set them in System Settings → Keyboard → Shortcuts → iwannaread." The X11 session has no KDE, and the sentence does not say which key. |
| [02-held-key-after-branch.png](02-held-key-after-branch.png) | This branch: "Alt+Shift+A (for toggle-arrange) is held by another program. Or bind "iwannaread ctl toggle" to a key yourself." |

[`before.log`](before.log) and [`after.log`](after.log) hold each run's commit, the load average, what the holder bound and the app's hotkey lines (`hotkey held by another client`, and on the branch `hotkey taken … sentence=…`).

The game window (`iwr-novel`) draws black in this session; it is not what these shots check. In both, the shortcut list still shows Alt+Shift+A next to "Move or resize the overlay" although that key is held; that is the same on `main` and this branch.

Not shot: the other sentence the work changed, `Unavailable::NotAWindow` in `crates/bus/src/press.rs` ("Enter and clicks can be watched only for a game window read directly (on Windows, or on X11 under Linux)…"). Linux never shows it on screen: Settings shows only `press::session_allows()`'s reasons (Wayland, a capture card), and a refused press watch goes only to the pipeline log (`press_watch` with `why`). On X11 every capture goes through the X11 backend, which watches presses even for `--capture output`, so the sentence is not reached there.
